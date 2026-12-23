#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <CoreWLAN/CoreWLAN.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreMediaIO/CMIOHardware.h>
#if defined(__MAC_OS_X_VERSION_MAX_ALLOWED) && __MAC_OS_X_VERSION_MAX_ALLOWED >= 140200
#import <CoreAudio/AudioHardwareTapping.h>
#import <CoreAudio/CATapDescription.h>
#endif
#import <AudioToolbox/AudioServices.h>
#import <Carbon/Carbon.h>
#import <IOKit/IOKitLib.h>
#import <IOKit/pwr_mgt/IOPMLib.h>
#import <UserNotifications/UserNotifications.h>
#include <dlfcn.h>
#include <libproc.h>
#include <mach/mach_time.h>
#include <malloc/malloc.h>
#include <pthread.h>
#include <math.h>
#include <signal.h>
#include <stdatomic.h>
#include <string.h>
#include <sys/proc.h>
#include <sys/resource.h>
#include <sys/sysctl.h>
#include <time.h>
#include <unistd.h>

typedef struct IOReportSubscriptionRef* IOReportSubscriptionRef;
extern CFDictionaryRef IOReportCopyChannelsInGroup(CFStringRef group, CFStringRef subgroup, uint64_t a, uint64_t b, uint64_t c);
extern void IOReportMergeChannels(CFDictionaryRef a, CFDictionaryRef b, CFTypeRef null);
extern IOReportSubscriptionRef IOReportCreateSubscription(void* a, CFMutableDictionaryRef channels, CFMutableDictionaryRef* subbed, uint64_t cid, CFTypeRef b);
extern CFDictionaryRef IOReportCreateSamples(IOReportSubscriptionRef sub, CFMutableDictionaryRef subbed, CFTypeRef a);
extern CFDictionaryRef IOReportCreateSamplesDelta(CFDictionaryRef prev, CFDictionaryRef curr, CFTypeRef a);
extern CFStringRef IOReportChannelGetGroup(CFDictionaryRef ch);
extern CFStringRef IOReportChannelGetChannelName(CFDictionaryRef ch);
extern CFStringRef IOReportChannelGetUnitLabel(CFDictionaryRef ch);
extern int64_t IOReportSimpleGetIntegerValue(CFDictionaryRef ch, int32_t idx);
extern int32_t IOReportStateGetCount(CFDictionaryRef ch);
extern CFStringRef IOReportStateGetNameForIndex(CFDictionaryRef ch, int32_t idx);
extern int64_t IOReportStateGetResidency(CFDictionaryRef ch, int32_t idx);

typedef struct {
    double gpu_watts;
    double cpu_watts;
    double ane_watts;
    double dram_watts;
    uint32_t e_mhz;
    uint32_t p_mhz;
    uint32_t gpu_mhz;
    uint8_t e_active_pct;
    uint8_t p_active_pct;
    uint8_t gpu_active_pct;
    uint8_t valid;
    double dram_read_gbps;
    double dram_write_gbps;
    double dram_bw_gbps;
} AppleSiliconMetricsC;

typedef struct {
    uint64_t total_bytes;
    uint64_t important_avail_bytes;
    uint64_t strict_avail_bytes;
    uint8_t valid;
} ApfsDiskSpaceC;

typedef struct {
    char channel[48];
    char phy_mode[24];
    char security[32];
    uint32_t tx_rate_mbps;
    int32_t rssi_dbm;
    int32_t noise_dbm;
    int32_t snr_db;
    uint8_t connected;
} WifiNativeC;

static pthread_mutex_t g_ior_mutex = PTHREAD_MUTEX_INITIALIZER;
static IOReportSubscriptionRef g_sub = NULL;
static CFMutableDictionaryRef g_subbed = NULL;
static CFDictionaryRef g_prev_sample = NULL;
static uint64_t g_prev_ns = 0;
static AppleSiliconMetricsC g_last_metrics = {0};

static uint32_t g_e_freqs_mhz[32];
static int g_e_freq_count = 0;
static uint32_t g_p_freqs_mhz[32];
static int g_p_freq_count = 0;
static uint32_t g_gpu_freqs_mhz[32];
static int g_gpu_freq_count = 0;
static int g_freqs_loaded = 0;

static int load_pmgr_freqs(io_object_t obj, CFStringRef prop, uint32_t *out_mhz, int max_n) {
    CFTypeRef val = IORegistryEntryCreateCFProperty(obj, prop, kCFAllocatorDefault, 0);
    if (!val) return 0;
    int count = 0;
    if (CFGetTypeID(val) == CFDataGetTypeID()) {
        CFDataRef data = (CFDataRef)val;
        CFIndex len = CFDataGetLength(data);
        const uint32_t *words = (const uint32_t *)CFDataGetBytePtr(data);
        CFIndex pairs = len / 8;
        for (CFIndex i = 0; i < pairs && count < max_n; i++) {
            uint32_t raw = words[i * 2];
            if (raw == 0) continue;
            uint32_t mhz = (raw > 10000000U) ? (raw / 1000000U) : (raw / 1000U);
            if (mhz > 0) {
                out_mhz[count++] = mhz;
            }
        }
    }
    CFRelease(val);
    return count;
}

static void ensure_pmgr_freqs_loaded(void) {
    if (g_freqs_loaded) return;
    g_freqs_loaded = 1;
    io_iterator_t iter = 0;
    if (IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("AppleARMIODevice"), &iter) != KERN_SUCCESS) {
        return;
    }
    io_object_t obj;
    while ((obj = IOIteratorNext(iter)) != 0) {
        io_name_t name = {0};
        IORegistryEntryGetName(obj, name);
        if (strcmp(name, "pmgr") == 0) {
            g_e_freq_count = load_pmgr_freqs(obj, CFSTR("voltage-states1-sram"), g_e_freqs_mhz, 32);
            g_p_freq_count = load_pmgr_freqs(obj, CFSTR("voltage-states5-sram"), g_p_freqs_mhz, 32);
            g_gpu_freq_count = load_pmgr_freqs(obj, CFSTR("voltage-states9-sram"), g_gpu_freqs_mhz, 32);
            IOObjectRelease(obj);
            break;
        }
        IOObjectRelease(obj);
    }
    IOObjectRelease(iter);
}

static void accumulate_cluster_states(
    CFDictionaryRef ch,
    const uint32_t *freqs_mhz,
    int freq_count,
    int64_t *idle_acc,
    int64_t *active_acc,
    double *weighted_mhz_acc
) {
    int32_t cnt = IOReportStateGetCount(ch);
    int active_idx = 0;
    for (int32_t i = 0; i < cnt; i++) {
        int64_t res = IOReportStateGetResidency(ch, i);
        CFStringRef sname_cf = IOReportStateGetNameForIndex(ch, i);
        NSString *sname = (__bridge NSString *)sname_cf;
        BOOL is_idle = sname && ([sname isEqualToString:@"IDLE"] || [sname isEqualToString:@"OFF"] || [sname isEqualToString:@"DOWN"]);
        if (is_idle) {
            if (res > 0) *idle_acc += res;
        } else {
            if (res > 0) {
                *active_acc += res;
                if (freq_count > 0) {
                    int idx = active_idx < freq_count ? active_idx : (freq_count - 1);
                    *weighted_mhz_acc += (double)res * (double)freqs_mhz[idx];
                }
            }
            active_idx++;
        }
    }
}

int sp_sample_apple_silicon_metrics(AppleSiliconMetricsC *out) {
    if (!out) return 0;
    memset(out, 0, sizeof(*out));

    pthread_mutex_lock(&g_ior_mutex);
    ensure_pmgr_freqs_loaded();

    if (!g_sub) {
        CFDictionaryRef energy = IOReportCopyChannelsInGroup(CFSTR("Energy Model"), NULL, 0, 0, 0);
        if (!energy) {
            pthread_mutex_unlock(&g_ior_mutex);
            return 0;
        }
        CFMutableDictionaryRef merged = CFDictionaryCreateMutableCopy(kCFAllocatorDefault, 0, energy);
        CFRelease(energy);
        if (!merged) {
            pthread_mutex_unlock(&g_ior_mutex);
            return 0;
        }
        CFDictionaryRef cpuStats = IOReportCopyChannelsInGroup(CFSTR("CPU Stats"), CFSTR("CPU Complex Performance States"), 0, 0, 0);
        if (cpuStats) {
            IOReportMergeChannels(merged, cpuStats, NULL);
            CFRelease(cpuStats);
        }
        CFDictionaryRef gpuStats = IOReportCopyChannelsInGroup(CFSTR("GPU Stats"), CFSTR("GPU Performance States"), 0, 0, 0);
        if (gpuStats) {
            IOReportMergeChannels(merged, gpuStats, NULL);
            CFRelease(gpuStats);
        }
        CFDictionaryRef amcStats = IOReportCopyChannelsInGroup(CFSTR("AMC Stats"), CFSTR("Perf Counters"), 0, 0, 0);
        if (amcStats) {
            IOReportMergeChannels(merged, amcStats, NULL);
            CFRelease(amcStats);
        }
        g_sub = IOReportCreateSubscription(NULL, merged, &g_subbed, 0, NULL);
        CFRelease(merged);
        if (!g_sub || !g_subbed) {
            pthread_mutex_unlock(&g_ior_mutex);
            return 0;
        }
    }

    uint64_t now_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    if (!g_prev_sample) {
        g_prev_sample = IOReportCreateSamples(g_sub, g_subbed, NULL);
        g_prev_ns = now_ns;
        pthread_mutex_unlock(&g_ior_mutex);
        return 0;
    }

    if (now_ns > g_prev_ns && (now_ns - g_prev_ns) < 120000000ULL && g_last_metrics.valid) {
        *out = g_last_metrics;
        pthread_mutex_unlock(&g_ior_mutex);
        return 1;
    }

    CFDictionaryRef curr = IOReportCreateSamples(g_sub, g_subbed, NULL);
    if (!curr) {
        pthread_mutex_unlock(&g_ior_mutex);
        return 0;
    }

    double dt_sec = (now_ns > g_prev_ns) ? ((double)(now_ns - g_prev_ns) / 1e9) : 0.0;
    if (dt_sec < 0.02) {
        CFRelease(curr);
        if (g_last_metrics.valid) {
            *out = g_last_metrics;
            pthread_mutex_unlock(&g_ior_mutex);
            return 1;
        }
        pthread_mutex_unlock(&g_ior_mutex);
        return 0;
    }

    CFDictionaryRef delta = IOReportCreateSamplesDelta(g_prev_sample, curr, NULL);
    CFRelease(g_prev_sample);
    g_prev_sample = curr;
    g_prev_ns = now_ns;
    if (!delta) {
        pthread_mutex_unlock(&g_ior_mutex);
        return 0;
    }

    AppleSiliconMetricsC res = {0};
    int64_t e_idle = 0, e_active = 0;
    double e_wmhz = 0.0;
    int64_t p_idle = 0, p_active = 0;
    double p_wmhz = 0.0;
    int64_t g_idle = 0, g_active = 0;
    double g_wmhz = 0.0;
    double dcs_rd_bytes = 0.0;
    double dcs_wr_bytes = 0.0;
    double client_dcs_rd_bytes = 0.0;
    double client_dcs_wr_bytes = 0.0;

    @autoreleasepool {
        NSArray *channels = [(__bridge NSDictionary *)delta objectForKey:@"IOReportChannels"];
        for (id item in channels) {
            CFDictionaryRef ch = (__bridge CFDictionaryRef)item;
            NSString *grp = (__bridge NSString *)IOReportChannelGetGroup(ch);
            NSString *name = (__bridge NSString *)IOReportChannelGetChannelName(ch);
            if (!grp || !name) continue;

            if ([grp isEqualToString:@"Energy Model"]) {
                int64_t raw = IOReportSimpleGetIntegerValue(ch, 0);
                if (raw <= 0) continue;
                NSString *unit = [(__bridge NSString *)IOReportChannelGetUnitLabel(ch) stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
                double scale = 1e-3;
                if ([unit isEqualToString:@"nJ"]) scale = 1e-9;
                else if ([unit isEqualToString:@"uJ"]) scale = 1e-6;
                else if ([unit isEqualToString:@"mJ"]) scale = 1e-3;
                double watts = ((double)raw * scale) / dt_sec;

                if ([name isEqualToString:@"GPU Energy"]) {
                    res.gpu_watts += watts;
                } else if ([name isEqualToString:@"CPU Energy"]) {
                    res.cpu_watts += watts;
                } else if ([name hasPrefix:@"ANE"]) {
                    res.ane_watts += watts;
                } else if ([name hasPrefix:@"DRAM"]) {
                    res.dram_watts += watts;
                }
            } else if ([grp isEqualToString:@"CPU Stats"]) {
                if ([name isEqualToString:@"ECPU"] || [name isEqualToString:@"ECPU0"]) {
                    accumulate_cluster_states(ch, g_e_freqs_mhz, g_e_freq_count, &e_idle, &e_active, &e_wmhz);
                } else if ([name hasPrefix:@"PCPU"]) {
                    accumulate_cluster_states(ch, g_p_freqs_mhz, g_p_freq_count, &p_idle, &p_active, &p_wmhz);
                }
            } else if ([grp isEqualToString:@"GPU Stats"]) {
                if ([name isEqualToString:@"GPUPH"]) {
                    accumulate_cluster_states(ch, g_gpu_freqs_mhz, g_gpu_freq_count, &g_idle, &g_active, &g_wmhz);
                }
            } else if ([grp isEqualToString:@"AMC Stats"]) {
                int64_t raw = IOReportSimpleGetIntegerValue(ch, 0);
                if (raw <= 0) continue;
                NSString *unit = [(__bridge NSString *)IOReportChannelGetUnitLabel(ch) stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
                double scale = 1.0;
                if ([unit isEqualToString:@"KB"] || [unit isEqualToString:@"KiB"]) scale = 1024.0;
                else if ([unit isEqualToString:@"MB"] || [unit isEqualToString:@"MiB"]) scale = 1048576.0;
                double bytes = (double)raw * scale;
                if ([name isEqualToString:@"DCS RD"]) {
                    dcs_rd_bytes += bytes;
                } else if ([name isEqualToString:@"DCS WR"]) {
                    dcs_wr_bytes += bytes;
                } else if ([name hasSuffix:@" DCS RD"]) {
                    client_dcs_rd_bytes += bytes;
                } else if ([name hasSuffix:@" DCS WR"]) {
                    client_dcs_wr_bytes += bytes;
                }
            }
        }
    }
    CFRelease(delta);

    if (e_active + e_idle > 0) {
        res.e_active_pct = (uint8_t)fmin(100.0, fmax(0.0, llround((double)e_active * 100.0 / (double)(e_active + e_idle))));
    }
    if (e_active > 0 && e_wmhz > 0.0) {
        res.e_mhz = (uint32_t)llround(e_wmhz / (double)e_active);
    }
    if (p_active + p_idle > 0) {
        res.p_active_pct = (uint8_t)fmin(100.0, fmax(0.0, llround((double)p_active * 100.0 / (double)(p_active + p_idle))));
    }
    if (p_active > 0 && p_wmhz > 0.0) {
        res.p_mhz = (uint32_t)llround(p_wmhz / (double)p_active);
    }
    if (g_active + g_idle > 0) {
        res.gpu_active_pct = (uint8_t)fmin(100.0, fmax(0.0, llround((double)g_active * 100.0 / (double)(g_active + g_idle))));
    }
    if (g_active > 0 && g_wmhz > 0.0) {
        res.gpu_mhz = (uint32_t)llround(g_wmhz / (double)g_active);
    }

    double rd_bytes = dcs_rd_bytes > 0.0 ? dcs_rd_bytes : client_dcs_rd_bytes;
    double wr_bytes = dcs_wr_bytes > 0.0 ? dcs_wr_bytes : client_dcs_wr_bytes;
    res.dram_read_gbps = rd_bytes / (dt_sec * 1e9);
    res.dram_write_gbps = wr_bytes / (dt_sec * 1e9);
    res.dram_bw_gbps = res.dram_read_gbps + res.dram_write_gbps;

    res.valid = 1;
    g_last_metrics = res;
    *out = res;
    pthread_mutex_unlock(&g_ior_mutex);
    return 1;
}

int sp_read_thermal_pressure_level(void) {
    @autoreleasepool {
        return (int)[[NSProcessInfo processInfo] thermalState];
    }
}

int sp_read_wifi_native(WifiNativeC *out) {
    if (!out) return 0;
    memset(out, 0, sizeof(*out));
    @autoreleasepool {
        CWInterface *iface = [[CWWiFiClient sharedWiFiClient] interface];
        if (!iface || !iface.powerOn || !iface.wlanChannel || iface.rssiValue == 0) {
            return 0;
        }
        CWChannel *ch = iface.wlanChannel;
        const char *band = "";
        switch (ch.channelBand) {
            case kCWChannelBand2GHz: band = "2GHz"; break;
            case kCWChannelBand5GHz: band = "5GHz"; break;
            case kCWChannelBand6GHz: band = "6GHz"; break;
            default: band = ""; break;
        }
        const char *width = "";
        switch (ch.channelWidth) {
            case kCWChannelWidth20MHz: width = "20MHz"; break;
            case kCWChannelWidth40MHz: width = "40MHz"; break;
            case kCWChannelWidth80MHz: width = "80MHz"; break;
            case kCWChannelWidth160MHz: width = "160MHz"; break;
            default: width = ""; break;
        }
        if (band[0] != '\0' && width[0] != '\0') {
            snprintf(out->channel, sizeof(out->channel), "%ld (%s, %s)", (long)ch.channelNumber, band, width);
        } else {
            snprintf(out->channel, sizeof(out->channel), "%ld", (long)ch.channelNumber);
        }

        const char *phy = "Wi-Fi";
        switch (iface.activePHYMode) {
            case kCWPHYMode11ax: phy = "802.11ax"; break;
            case kCWPHYMode11ac: phy = "802.11ac"; break;
            case kCWPHYMode11n: phy = "802.11n"; break;
            case kCWPHYMode11g: phy = "802.11g"; break;
            case kCWPHYMode11a: phy = "802.11a"; break;
            default: phy = "Wi-Fi"; break;
        }
        snprintf(out->phy_mode, sizeof(out->phy_mode), "%s", phy);

        const char *sec = "PROTECTED";
        switch (iface.security) {
            case kCWSecurityNone: sec = "OPEN"; break;
            case kCWSecurityWPA2Personal: sec = "WPA2 PERSONAL"; break;
            case kCWSecurityWPA3Personal: sec = "WPA3 PERSONAL"; break;
            case kCWSecurityWPA3Transition:
            case kCWSecurityWPAPersonalMixed: sec = "WPA2/WPA3 PERSONAL"; break;
            case kCWSecurityWPA2Enterprise:
            case kCWSecurityWPA3Enterprise: sec = "WPA ENTERPRISE"; break;
            default: sec = "PROTECTED"; break;
        }
        snprintf(out->security, sizeof(out->security), "%s", sec);

        out->tx_rate_mbps = (uint32_t)llround(iface.transmitRate);
        out->rssi_dbm = (int32_t)iface.rssiValue;
        out->noise_dbm = (int32_t)iface.noiseMeasurement;
        out->snr_db = out->rssi_dbm - out->noise_dbm;
        out->connected = 1;
        return 1;
    }
}

typedef struct {
    uint32_t id;
    char name[96];
    uint8_t is_input;
    uint8_t is_output;
    uint8_t is_default_output;
    uint8_t is_default_input;
} AudioDeviceNativeC;

static AudioDeviceID default_audio_device(AudioObjectPropertySelector selector) {
    AudioObjectPropertyAddress addr = {
        selector,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    AudioDeviceID dev = kAudioObjectUnknown;
    UInt32 sz = sizeof(dev);
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &addr, 0, NULL, &sz, &dev) == noErr) {
        return dev;
    }
    return kAudioObjectUnknown;
}

static uint8_t audio_device_has_channels(AudioDeviceID dev, AudioObjectPropertyScope scope) {
    AudioObjectPropertyAddress addr = {
        kAudioDevicePropertyStreamConfiguration,
        scope,
        kAudioObjectPropertyElementMain
    };
    UInt32 sz = 0;
    if (AudioObjectGetPropertyDataSize(dev, &addr, 0, NULL, &sz) != noErr || sz < sizeof(AudioBufferList)) {
        return 0;
    }
    AudioBufferList *list = (AudioBufferList *)malloc(sz);
    if (!list) return 0;
    uint8_t has = 0;
    if (AudioObjectGetPropertyData(dev, &addr, 0, NULL, &sz, list) == noErr) {
        for (UInt32 i = 0; i < list->mNumberBuffers; i++) {
            if (list->mBuffers[i].mNumberChannels > 0) {
                has = 1;
                break;
            }
        }
    }
    free(list);
    return has;
}

int sp_list_audio_devices_native(AudioDeviceNativeC *out, int max_count) {
    if (!out || max_count <= 0) return 0;
    AudioObjectPropertyAddress addr = {
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    UInt32 sz = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &addr, 0, NULL, &sz) != noErr || sz == 0) {
        return 0;
    }
    int count = (int)(sz / sizeof(AudioDeviceID));
    if (count <= 0) return 0;
    AudioDeviceID *devs = (AudioDeviceID *)malloc(sz);
    if (!devs) return 0;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &addr, 0, NULL, &sz, devs) != noErr) {
        free(devs);
        return 0;
    }
    // The list can shrink between the size query and the read.
    count = (int)(sz / sizeof(AudioDeviceID));
    AudioDeviceID def_out = default_audio_device(kAudioHardwarePropertyDefaultOutputDevice);
    AudioDeviceID def_in = default_audio_device(kAudioHardwarePropertyDefaultInputDevice);

    int written = 0;
    for (int i = 0; i < count && written < max_count; i++) {
        AudioDeviceID dev = devs[i];
        uint8_t is_out = audio_device_has_channels(dev, kAudioDevicePropertyScopeOutput);
        uint8_t is_in = audio_device_has_channels(dev, kAudioDevicePropertyScopeInput);
        if (!is_out && !is_in) continue;

        AudioObjectPropertyAddress name_addr = {
            kAudioObjectPropertyName,
            kAudioObjectPropertyScopeGlobal,
            kAudioObjectPropertyElementMain
        };
        CFStringRef cf_name = NULL;
        UInt32 nsz = sizeof(cf_name);
        if (AudioObjectGetPropertyData(dev, &name_addr, 0, NULL, &nsz, &cf_name) != noErr || !cf_name) {
            continue;
        }
        AudioDeviceNativeC item = {0};
        item.id = (uint32_t)dev;
        item.is_output = is_out;
        item.is_input = is_in;
        item.is_default_output = (is_out && dev == def_out) ? 1 : 0;
        item.is_default_input = (is_in && dev == def_in) ? 1 : 0;
        if (!CFStringGetCString(cf_name, item.name, sizeof(item.name), kCFStringEncodingUTF8)) {
            snprintf(item.name, sizeof(item.name), "Device %u", (unsigned int)dev);
        }
        CFRelease(cf_name);
        out[written++] = item;
    }
    free(devs);
    return written;
}

int sp_set_default_audio_device_native(uint32_t device_id, int is_input) {
    AudioDeviceID dev = (AudioDeviceID)device_id;
    AudioObjectPropertyAddress addr = {
        is_input ? kAudioHardwarePropertyDefaultInputDevice : kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    if (AudioObjectSetPropertyData(kAudioObjectSystemObject, &addr, 0, NULL, sizeof(dev), &dev) != noErr) {
        return 0;
    }
    if (!is_input) {
        AudioObjectPropertyAddress sys_addr = {
            kAudioHardwarePropertyDefaultSystemOutputDevice,
            kAudioObjectPropertyScopeGlobal,
            kAudioObjectPropertyElementMain
        };
        AudioObjectSetPropertyData(kAudioObjectSystemObject, &sys_addr, 0, NULL, sizeof(dev), &dev);
    }
    return 1;
}

int sp_get_input_mute_native(uint8_t *muted) {
    if (!muted) return -1;
    AudioDeviceID in_dev = default_audio_device(kAudioHardwarePropertyDefaultInputDevice);
    if (in_dev == kAudioObjectUnknown) return -1;
    AudioObjectPropertyAddress m_addr = {
        kAudioDevicePropertyMute,
        kAudioDevicePropertyScopeInput,
        kAudioObjectPropertyElementMain
    };
    if (!AudioObjectHasProperty(in_dev, &m_addr)) return -1;
    UInt32 mute_val = 0;
    UInt32 msz = sizeof(mute_val);
    if (AudioObjectGetPropertyData(in_dev, &m_addr, 0, NULL, &msz, &mute_val) != noErr) {
        return -1;
    }
    *muted = mute_val ? 1 : 0;
    return 1;
}

int sp_set_input_mute_native(int muted) {
    AudioDeviceID in_dev = default_audio_device(kAudioHardwarePropertyDefaultInputDevice);
    if (in_dev == kAudioObjectUnknown) return 0;
    AudioObjectPropertyAddress m_addr = {
        kAudioDevicePropertyMute,
        kAudioDevicePropertyScopeInput,
        kAudioObjectPropertyElementMain
    };
    if (!AudioObjectHasProperty(in_dev, &m_addr)) return 0;
    Boolean settable = false;
    if (AudioObjectIsPropertySettable(in_dev, &m_addr, &settable) != noErr || !settable) {
        return 0;
    }
    UInt32 m = muted ? 1 : 0;
    return AudioObjectSetPropertyData(in_dev, &m_addr, 0, NULL, sizeof(m), &m) == noErr ? 1 : 0;
}

int sp_get_audio_volume_native(uint8_t *out_vol, uint8_t *in_vol, uint8_t *muted) {
    if (!out_vol || !in_vol || !muted) return 0;
    AudioDeviceID out_dev = default_audio_device(kAudioHardwarePropertyDefaultOutputDevice);
    if (out_dev == kAudioObjectUnknown) return 0;

    Float32 ovol = 0.0f;
    UInt32 osz = sizeof(ovol);
    AudioObjectPropertyAddress ov_addr = {
        kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
        kAudioDevicePropertyScopeOutput,
        kAudioObjectPropertyElementMain
    };
    if (AudioObjectGetPropertyData(out_dev, &ov_addr, 0, NULL, &osz, &ovol) != noErr) {
        return 0;
    }
    long o_pct = llround((double)ovol * 100.0);
    *out_vol = (uint8_t)(o_pct < 0 ? 0 : (o_pct > 100 ? 100 : o_pct));

    UInt32 mute_val = 0;
    UInt32 msz = sizeof(mute_val);
    AudioObjectPropertyAddress m_addr = {
        kAudioDevicePropertyMute,
        kAudioDevicePropertyScopeOutput,
        kAudioObjectPropertyElementMain
    };
    if (AudioObjectGetPropertyData(out_dev, &m_addr, 0, NULL, &msz, &mute_val) == noErr) {
        *muted = mute_val ? 1 : 0;
    } else {
        *muted = 0;
    }

    *in_vol = 50;
    AudioDeviceID in_dev = default_audio_device(kAudioHardwarePropertyDefaultInputDevice);
    if (in_dev != kAudioObjectUnknown) {
        Float32 ivol = 0.5f;
        UInt32 isz = sizeof(ivol);
        AudioObjectPropertyAddress iv_addr = {
            kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
            kAudioDevicePropertyScopeInput,
            kAudioObjectPropertyElementMain
        };
        if (AudioObjectGetPropertyData(in_dev, &iv_addr, 0, NULL, &isz, &ivol) == noErr) {
            long i_pct = llround((double)ivol * 100.0);
            *in_vol = (uint8_t)(i_pct < 0 ? 0 : (i_pct > 100 ? 100 : i_pct));
        }
    }
    return 1;
}

int sp_set_audio_volume_native(int out_vol, int in_vol, int muted) {
    if (out_vol >= 0 || muted >= 0) {
        AudioDeviceID out_dev = default_audio_device(kAudioHardwarePropertyDefaultOutputDevice);
        if (out_dev == kAudioObjectUnknown) return 0;

        if (out_vol >= 0) {
            int clamped = out_vol > 100 ? 100 : out_vol;
            Float32 v = (Float32)clamped / 100.0f;
            AudioObjectPropertyAddress ov_addr = {
                kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
                kAudioDevicePropertyScopeOutput,
                kAudioObjectPropertyElementMain
            };
            if (AudioObjectSetPropertyData(out_dev, &ov_addr, 0, NULL, sizeof(v), &v) != noErr) {
                return 0;
            }
            if (clamped > 0 && muted < 0) {
                UInt32 m = 0;
                AudioObjectPropertyAddress m_addr = {
                    kAudioDevicePropertyMute,
                    kAudioDevicePropertyScopeOutput,
                    kAudioObjectPropertyElementMain
                };
                AudioObjectSetPropertyData(out_dev, &m_addr, 0, NULL, sizeof(m), &m);
            }
        }
        if (muted >= 0) {
            UInt32 m = muted ? 1 : 0;
            AudioObjectPropertyAddress m_addr = {
                kAudioDevicePropertyMute,
                kAudioDevicePropertyScopeOutput,
                kAudioObjectPropertyElementMain
            };
            if (AudioObjectSetPropertyData(out_dev, &m_addr, 0, NULL, sizeof(m), &m) != noErr) {
                return 0;
            }
        }
    }

    if (in_vol >= 0) {
        AudioDeviceID in_dev = default_audio_device(kAudioHardwarePropertyDefaultInputDevice);
        if (in_dev != kAudioObjectUnknown) {
            int clamped = in_vol > 100 ? 100 : in_vol;
            Float32 v = (Float32)clamped / 100.0f;
            AudioObjectPropertyAddress iv_addr = {
                kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
                kAudioDevicePropertyScopeInput,
                kAudioObjectPropertyElementMain
            };
            AudioObjectSetPropertyData(in_dev, &iv_addr, 0, NULL, sizeof(v), &v);
        }
    }
    return 1;
}

typedef void (*GlobalHotkeyCallback)(void);
static GlobalHotkeyCallback g_hotkey_cb = NULL;
static GlobalHotkeyCallback g_mic_hotkey_cb = NULL;
static EventHotKeyRef g_hotkey_ref = NULL;
static EventHotKeyRef g_mic_hotkey_ref = NULL;
static EventHandlerRef g_handler_ref = NULL;

static OSStatus sp_hotkey_handler(EventHandlerCallRef next, EventRef event, void *user_data) {
    (void)next;
    (void)user_data;
    if (GetEventClass(event) == kEventClassKeyboard && GetEventKind(event) == kEventHotKeyPressed) {
        EventHotKeyID hk_id = {0, 0};
        if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL, sizeof(hk_id), NULL, &hk_id) == noErr) {
            if (hk_id.id == 2) {
                if (g_mic_hotkey_cb) g_mic_hotkey_cb();
                return noErr;
            }
        }
        if (g_hotkey_cb) {
            g_hotkey_cb();
        }
    }
    return noErr;
}

static void ensure_hotkey_handler_installed(void) {
    if (!g_handler_ref) {
        EventTypeSpec spec = { kEventClassKeyboard, kEventHotKeyPressed };
        InstallApplicationEventHandler(&sp_hotkey_handler, 1, &spec, NULL, &g_handler_ref);
    }
}

static UInt32 sp_carbon_modifiers(uint32_t bits) {
    UInt32 mods = 0;
    if (bits & 1) mods |= cmdKey;
    if (bits & 2) mods |= shiftKey;
    if (bits & 4) mods |= optionKey;
    if (bits & 8) mods |= controlKey;
    return mods;
}

int sp_register_global_hotkey(int enabled, uint32_t key_code, uint32_t modifier_bits, GlobalHotkeyCallback callback) {
    g_hotkey_cb = callback;
    void (^work)(void) = ^{
        if (g_hotkey_ref) {
            UnregisterEventHotKey(g_hotkey_ref);
            g_hotkey_ref = NULL;
        }
        if (enabled <= 0 || !callback || modifier_bits == 0 || key_code > 0x7F) {
            return;
        }
        ensure_hotkey_handler_installed();
        EventHotKeyID hk_id = { 'STPL', 1 };
        RegisterEventHotKey((UInt32)key_code, sp_carbon_modifiers(modifier_bits), hk_id, GetApplicationEventTarget(), 0, &g_hotkey_ref);
    };
    if ([NSThread isMainThread]) {
        work();
    } else {
        dispatch_async(dispatch_get_main_queue(), work);
    }
    return 1;
}

int sp_register_mic_mute_hotkey(int enabled, uint32_t key_code, uint32_t modifier_bits, GlobalHotkeyCallback callback) {
    g_mic_hotkey_cb = callback;
    void (^work)(void) = ^{
        if (g_mic_hotkey_ref) {
            UnregisterEventHotKey(g_mic_hotkey_ref);
            g_mic_hotkey_ref = NULL;
        }
        if (enabled <= 0 || !callback || modifier_bits == 0 || key_code > 0x7F) {
            return;
        }
        ensure_hotkey_handler_installed();
        EventHotKeyID hk_id = { 'STPL', 2 };
        RegisterEventHotKey((UInt32)key_code, sp_carbon_modifiers(modifier_bits), hk_id, GetApplicationEventTarget(), 0, &g_mic_hotkey_ref);
    };
    if ([NSThread isMainThread]) {
        work();
    } else {
        dispatch_async(dispatch_get_main_queue(), work);
    }
    return 1;
}

int sp_post_user_notification(const char *title, const char *subtitle) {
    if (!title) return 0;
    @autoreleasepool {
        NSString *bundleId = [[NSBundle mainBundle] bundleIdentifier];
        if (!bundleId || bundleId.length == 0) {
            return 0;
        }
        NSString *nsTitle = [NSString stringWithUTF8String:title] ?: @"StatPulse";
        NSString *nsSub = (subtitle && subtitle[0] != '\0') ? [NSString stringWithUTF8String:subtitle] : nil;

        UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
        [center requestAuthorizationWithOptions:(UNAuthorizationOptionAlert | UNAuthorizationOptionSound)
                              completionHandler:^(BOOL granted, NSError * _Nullable error) {
            (void)error;
            if (!granted) return;
            UNMutableNotificationContent *content = [[UNMutableNotificationContent alloc] init];
            content.title = @"StatPulse";
            if (nsSub) {
                content.subtitle = nsTitle;
                content.body = nsSub;
            } else {
                content.body = nsTitle;
            }
            NSString *ident = [[NSUUID UUID] UUIDString];
            UNNotificationRequest *req = [UNNotificationRequest requestWithIdentifier:ident
                                                                              content:content
                                                                              trigger:nil];
            [center addNotificationRequest:req withCompletionHandler:nil];
        }];
        return 1;
    }
}

int sp_read_apfs_disk_space(ApfsDiskSpaceC *out) {
    if (!out) return 0;
    memset(out, 0, sizeof(*out));
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:@"/"];
        NSError *err = nil;
        NSDictionary<NSURLResourceKey, id> *vals = [url resourceValuesForKeys:@[
            NSURLVolumeTotalCapacityKey,
            NSURLVolumeAvailableCapacityKey,
            NSURLVolumeAvailableCapacityForImportantUsageKey
        ] error:&err];
        if (!vals || err) {
            return 0;
        }
        NSNumber *total = vals[NSURLVolumeTotalCapacityKey];
        NSNumber *strictAvail = vals[NSURLVolumeAvailableCapacityKey];
        NSNumber *importantAvail = vals[NSURLVolumeAvailableCapacityForImportantUsageKey];
        if (!total || !strictAvail) {
            return 0;
        }
        out->total_bytes = [total unsignedLongLongValue];
        out->strict_avail_bytes = [strictAvail unsignedLongLongValue];
        out->important_avail_bytes = importantAvail ? [importantAvail unsignedLongLongValue] : out->strict_avail_bytes;
        out->valid = 1;
        return 1;
    }
}

typedef struct {
    uint64_t phys_footprint_bytes;
    uint64_t billed_energy_nj;
    uint64_t serviced_energy_nj;
    uint64_t disk_read_bytes;
    uint64_t disk_write_bytes;
    uint8_t valid;
} ProcRusageC;

int sp_read_proc_rusage(int32_t pid, ProcRusageC *out) {
    if (!out || pid <= 0) return 0;
    memset(out, 0, sizeof(*out));
    struct rusage_info_v4 info;
    memset(&info, 0, sizeof(info));
    if (proc_pid_rusage((int)pid, RUSAGE_INFO_V4, (rusage_info_t *)&info) != 0) {
        return 0;
    }
    out->phys_footprint_bytes = info.ri_phys_footprint;
    out->billed_energy_nj = info.ri_billed_energy;
    out->serviced_energy_nj = info.ri_serviced_energy;
    out->disk_read_bytes = info.ri_diskio_bytesread;
    out->disk_write_bytes = info.ri_diskio_byteswritten;
    out->valid = 1;
    return 1;
}

typedef struct {
    int32_t pid;
    uint32_t object_id;
    char name[96];
    char bundle_id[128];
    uint8_t is_running_output;
    float volume;
    uint8_t muted;
} AudioProcessNativeC;

#define MAX_AUDIO_TAP_SLOTS 16

typedef struct {
    uint8_t active;
    int32_t pid;
    AudioObjectID tap_id;
    AudioDeviceID agg_id;
    AudioDeviceIOProcID io_proc;
    _Atomic float gain;
    float requested_volume;
    uint8_t muted;
    // Output device the aggregate device plays through; a default-output
    // change leaves the tap stuck on this device until it is rebuilt.
    CFStringRef out_uid;
} AudioTapSlot;

static pthread_mutex_t g_tap_mutex = PTHREAD_MUTEX_INITIALIZER;
static AudioTapSlot g_tap_slots[MAX_AUDIO_TAP_SLOTS];

int sp_audio_mixer_supported(void) {
#if defined(__MAC_OS_X_VERSION_MAX_ALLOWED) && __MAC_OS_X_VERSION_MAX_ALLOWED >= 140200
    if (@available(macOS 14.2, *)) {
        return 1;
    }
#endif
    return 0;
}

static void destroy_tap_slot_locked(AudioTapSlot *slot) {
    if (!slot || !slot->active) return;
#if defined(__MAC_OS_X_VERSION_MAX_ALLOWED) && __MAC_OS_X_VERSION_MAX_ALLOWED >= 140200
    if (@available(macOS 14.2, *)) {
        if (slot->agg_id != kAudioObjectUnknown) {
            if (slot->io_proc != NULL) {
                AudioDeviceStop(slot->agg_id, slot->io_proc);
                AudioDeviceDestroyIOProcID(slot->agg_id, slot->io_proc);
            }
            AudioHardwareDestroyAggregateDevice(slot->agg_id);
        }
        if (slot->tap_id != kAudioObjectUnknown) {
            AudioHardwareDestroyProcessTap(slot->tap_id);
        }
    }
#endif
    if (slot->out_uid) {
        CFRelease(slot->out_uid);
    }
    memset(slot, 0, sizeof(*slot));
    slot->tap_id = kAudioObjectUnknown;
    slot->agg_id = kAudioObjectUnknown;
}

void sp_cleanup_audio_taps(void) {
    pthread_mutex_lock(&g_tap_mutex);
    for (int i = 0; i < MAX_AUDIO_TAP_SLOTS; i++) {
        if (g_tap_slots[i].active) {
            destroy_tap_slot_locked(&g_tap_slots[i]);
        }
    }
    pthread_mutex_unlock(&g_tap_mutex);
}

static AudioTapSlot *find_tap_slot_locked(int32_t pid) {
    for (int i = 0; i < MAX_AUDIO_TAP_SLOTS; i++) {
        if (g_tap_slots[i].active && g_tap_slots[i].pid == pid) {
            return &g_tap_slots[i];
        }
    }
    return NULL;
}

static void prune_dead_tap_slots_locked(void) {
    for (int i = 0; i < MAX_AUDIO_TAP_SLOTS; i++) {
        if (g_tap_slots[i].active && g_tap_slots[i].pid > 0) {
            if (kill((pid_t)g_tap_slots[i].pid, 0) != 0 && errno == ESRCH) {
                destroy_tap_slot_locked(&g_tap_slots[i]);
            }
        }
    }
}

int sp_list_audio_processes_native(AudioProcessNativeC *out, int max_count) {
    if (!out || max_count <= 0) return 0;
#if defined(__MAC_OS_X_VERSION_MAX_ALLOWED) && __MAC_OS_X_VERSION_MAX_ALLOWED >= 140200
    if (@available(macOS 14.2, *)) {
        @autoreleasepool {
            pthread_mutex_lock(&g_tap_mutex);
            prune_dead_tap_slots_locked();
            pthread_mutex_unlock(&g_tap_mutex);

            AudioObjectPropertyAddress list_addr = {
                kAudioHardwarePropertyProcessObjectList,
                kAudioObjectPropertyScopeGlobal,
                kAudioObjectPropertyElementMain
            };
            UInt32 sz = 0;
            if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &list_addr, 0, NULL, &sz) != noErr || sz == 0) {
                return 0;
            }
            int total = (int)(sz / sizeof(AudioObjectID));
            if (total <= 0) return 0;
            AudioObjectID *objs = (AudioObjectID *)malloc(sz);
            if (!objs) return 0;
            if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &list_addr, 0, NULL, &sz, objs) != noErr) {
                free(objs);
                return 0;
            }
            total = (int)(sz / sizeof(AudioObjectID));

            pid_t self_pid = getpid();
            int written = 0;
            for (int i = 0; i < total && written < max_count; i++) {
                AudioObjectID obj = objs[i];
                pid_t pid = 0;
                UInt32 psz = sizeof(pid);
                AudioObjectPropertyAddress pid_addr = {
                    kAudioProcessPropertyPID,
                    kAudioObjectPropertyScopeGlobal,
                    kAudioObjectPropertyElementMain
                };
                if (AudioObjectGetPropertyData(obj, &pid_addr, 0, NULL, &psz, &pid) != noErr || pid <= 0 || pid == self_pid) {
                    continue;
                }

                UInt32 running_out = 0;
                UInt32 rsz = sizeof(running_out);
                AudioObjectPropertyAddress run_addr = {
                    kAudioProcessPropertyIsRunningOutput,
                    kAudioObjectPropertyScopeGlobal,
                    kAudioObjectPropertyElementMain
                };
                (void)AudioObjectGetPropertyData(obj, &run_addr, 0, NULL, &rsz, &running_out);

                pthread_mutex_lock(&g_tap_mutex);
                AudioTapSlot *slot = find_tap_slot_locked((int32_t)pid);
                float vol = slot ? slot->requested_volume : 1.0f;
                uint8_t muted = slot ? slot->muted : 0;
                uint8_t has_slot = slot ? 1 : 0;
                pthread_mutex_unlock(&g_tap_mutex);

                if (running_out == 0 && !has_slot) {
                    continue;
                }

                AudioProcessNativeC item = {0};
                item.pid = (int32_t)pid;
                item.object_id = (uint32_t)obj;
                item.is_running_output = running_out ? 1 : 0;
                item.volume = vol;
                item.muted = muted;

                CFStringRef cf_bid = NULL;
                UInt32 bsz = sizeof(cf_bid);
                AudioObjectPropertyAddress bid_addr = {
                    kAudioProcessPropertyBundleID,
                    kAudioObjectPropertyScopeGlobal,
                    kAudioObjectPropertyElementMain
                };
                if (AudioObjectGetPropertyData(obj, &bid_addr, 0, NULL, &bsz, &cf_bid) == noErr && cf_bid) {
                    CFStringGetCString(cf_bid, item.bundle_id, sizeof(item.bundle_id), kCFStringEncodingUTF8);
                    CFRelease(cf_bid);
                }

                NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
                NSString *locName = app.localizedName;
                if (locName && locName.length > 0) {
                    snprintf(item.name, sizeof(item.name), "%s", [locName UTF8String]);
                } else if (item.bundle_id[0] != '\0') {
                    const char *dot = strrchr(item.bundle_id, '.');
                    snprintf(item.name, sizeof(item.name), "%s", dot && dot[1] ? dot + 1 : item.bundle_id);
                } else {
                    char pbuf[256] = {0};
                    if (proc_name((int)pid, pbuf, sizeof(pbuf)) > 0) {
                        snprintf(item.name, sizeof(item.name), "%s", pbuf);
                    } else {
                        snprintf(item.name, sizeof(item.name), "PID %d", (int)pid);
                    }
                }
                out[written++] = item;
            }
            free(objs);
            return written;
        }
    }
#endif
    return 0;
}

int sp_set_app_audio_volume_native(int32_t pid, uint32_t object_id, float volume, int muted) {
#if defined(__MAC_OS_X_VERSION_MAX_ALLOWED) && __MAC_OS_X_VERSION_MAX_ALLOWED >= 140200
    if (@available(macOS 14.2, *)) {
        if (pid <= 0) return 0;
        if (volume < 0.0f) volume = 0.0f;
        if (volume > 1.5f) volume = 1.5f;
        uint8_t is_muted = muted ? 1 : 0;
        float eff_gain = is_muted ? 0.0f : volume;

        pthread_mutex_lock(&g_tap_mutex);
        AudioTapSlot *existing = find_tap_slot_locked(pid);
        if (fabsf(volume - 1.0f) < 0.01f && !is_muted) {
            if (existing) {
                destroy_tap_slot_locked(existing);
            }
            pthread_mutex_unlock(&g_tap_mutex);
            return 1;
        }
        if (existing) {
            existing->requested_volume = volume;
            existing->muted = is_muted;
            atomic_store_explicit(&existing->gain, eff_gain, memory_order_relaxed);
            pthread_mutex_unlock(&g_tap_mutex);
            return 1;
        }

        AudioTapSlot *slot = NULL;
        for (int i = 0; i < MAX_AUDIO_TAP_SLOTS; i++) {
            if (!g_tap_slots[i].active) {
                slot = &g_tap_slots[i];
                break;
            }
        }
        if (!slot) {
            pthread_mutex_unlock(&g_tap_mutex);
            return 0;
        }

        @autoreleasepool {
            AudioObjectID proc_obj = (AudioObjectID)object_id;
            if (proc_obj == kAudioObjectUnknown || proc_obj == 0) {
                AudioObjectPropertyAddress trans_addr = {
                    kAudioHardwarePropertyTranslatePIDToProcessObject,
                    kAudioObjectPropertyScopeGlobal,
                    kAudioObjectPropertyElementMain
                };
                pid_t p = (pid_t)pid;
                UInt32 out_sz = sizeof(proc_obj);
                if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &trans_addr, sizeof(p), &p, &out_sz, &proc_obj) != noErr) {
                    pthread_mutex_unlock(&g_tap_mutex);
                    return 0;
                }
            }

            AudioDeviceID def_out = default_audio_device(kAudioHardwarePropertyDefaultOutputDevice);
            if (def_out == kAudioObjectUnknown) {
                pthread_mutex_unlock(&g_tap_mutex);
                return 0;
            }
            CFStringRef out_uid = NULL;
            UInt32 u_sz = sizeof(out_uid);
            AudioObjectPropertyAddress uid_addr = {
                kAudioDevicePropertyDeviceUID,
                kAudioObjectPropertyScopeGlobal,
                kAudioObjectPropertyElementMain
            };
            if (AudioObjectGetPropertyData(def_out, &uid_addr, 0, NULL, &u_sz, &out_uid) != noErr || !out_uid) {
                pthread_mutex_unlock(&g_tap_mutex);
                return 0;
            }

            CATapDescription *desc = [[CATapDescription alloc] initStereoMixdownOfProcesses:@[@((unsigned int)proc_obj)]];
            if (!desc) {
                CFRelease(out_uid);
                pthread_mutex_unlock(&g_tap_mutex);
                return 0;
            }
            desc.muteBehavior = CATapMutedWhenTapped;
            [desc setPrivate:YES];
            NSString *tapUIDString = [desc.UUID UUIDString];

            AudioObjectID tap_id = kAudioObjectUnknown;
            OSStatus st = AudioHardwareCreateProcessTap(desc, &tap_id);
            if (st != noErr || tap_id == kAudioObjectUnknown) {
                CFRelease(out_uid);
                pthread_mutex_unlock(&g_tap_mutex);
                return 0;
            }

            NSString *outUidStr = CFBridgingRelease(out_uid);
            NSDictionary *aggDesc = @{
                @kAudioAggregateDeviceNameKey: [NSString stringWithFormat:@"StatPulseTap-%d", (int)pid],
                @kAudioAggregateDeviceUIDKey: [[NSUUID UUID] UUIDString],
                @kAudioAggregateDeviceIsPrivateKey: @YES,
                @kAudioAggregateDeviceMainSubDeviceKey: outUidStr,
                @kAudioAggregateDeviceSubDeviceListKey: @[
                    @{ @kAudioSubDeviceUIDKey: outUidStr }
                ],
                @kAudioAggregateDeviceTapAutoStartKey: @YES,
                @kAudioAggregateDeviceTapListKey: @[
                    @{
                        @kAudioSubTapUIDKey: tapUIDString,
                        @kAudioSubTapDriftCompensationKey: @YES
                    }
                ]
            };

            AudioDeviceID agg_id = kAudioObjectUnknown;
            st = AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)aggDesc, &agg_id);
            if (st != noErr || agg_id == kAudioObjectUnknown) {
                AudioHardwareDestroyProcessTap(tap_id);
                pthread_mutex_unlock(&g_tap_mutex);
                return 0;
            }

            memset(slot, 0, sizeof(*slot));
            slot->active = 1;
            slot->pid = pid;
            slot->tap_id = tap_id;
            slot->agg_id = agg_id;
            slot->requested_volume = volume;
            slot->muted = is_muted;
            slot->out_uid = (__bridge_retained CFStringRef)outUidStr;
            atomic_store_explicit(&slot->gain, eff_gain, memory_order_relaxed);

            AudioTapSlot *slot_ptr = slot;
            AudioDeviceIOProcID io_proc = NULL;
            st = AudioDeviceCreateIOProcIDWithBlock(&io_proc, agg_id, NULL, ^(
                const AudioTimeStamp *inNow,
                const AudioBufferList *inInputData,
                const AudioTimeStamp *inInputTime,
                AudioBufferList *outOutputData,
                const AudioTimeStamp *inOutputTime
            ) {
                (void)inNow;
                (void)inInputTime;
                (void)inOutputTime;
                if (!outOutputData || !inInputData) return;
                float gain = atomic_load_explicit(&slot_ptr->gain, memory_order_relaxed);
                UInt32 bufs = outOutputData->mNumberBuffers < inInputData->mNumberBuffers
                    ? outOutputData->mNumberBuffers
                    : inInputData->mNumberBuffers;
                for (UInt32 b = 0; b < bufs; b++) {
                    const AudioBuffer *inBuf = &inInputData->mBuffers[b];
                    AudioBuffer *outBuf = &outOutputData->mBuffers[b];
                    if (!inBuf->mData || !outBuf->mData) continue;
                    UInt32 bytes = inBuf->mDataByteSize < outBuf->mDataByteSize
                        ? inBuf->mDataByteSize
                        : outBuf->mDataByteSize;
                    UInt32 samples = bytes / sizeof(float);
                    const float *src = (const float *)inBuf->mData;
                    float *dst = (float *)outBuf->mData;
                    for (UInt32 s = 0; s < samples; s++) {
                        float v = src[s] * gain;
                        if (v > 1.0f) v = 1.0f;
                        else if (v < -1.0f) v = -1.0f;
                        dst[s] = v;
                    }
                    outBuf->mDataByteSize = bytes;
                }
            });
            if (st != noErr || io_proc == NULL) {
                destroy_tap_slot_locked(slot);
                pthread_mutex_unlock(&g_tap_mutex);
                return 0;
            }
            slot->io_proc = io_proc;
            if (AudioDeviceStart(agg_id, io_proc) != noErr) {
                destroy_tap_slot_locked(slot);
                pthread_mutex_unlock(&g_tap_mutex);
                return 0;
            }
            pthread_mutex_unlock(&g_tap_mutex);
            return 1;
        }
    }
#endif
    (void)pid;
    (void)object_id;
    (void)volume;
    (void)muted;
    return 0;
}

// Rebuilds every tap whose aggregate device still targets a previous default
// output, preserving each app's volume and mute state. Returns the number of
// taps rebuilt.
int sp_rebind_audio_taps_to_default_output(void) {
#if defined(__MAC_OS_X_VERSION_MAX_ALLOWED) && __MAC_OS_X_VERSION_MAX_ALLOWED >= 140200
    if (@available(macOS 14.2, *)) {
        @autoreleasepool {
            pthread_mutex_lock(&g_tap_mutex);
            int any_active = 0;
            for (int i = 0; i < MAX_AUDIO_TAP_SLOTS; i++) {
                if (g_tap_slots[i].active && g_tap_slots[i].out_uid) {
                    any_active = 1;
                    break;
                }
            }
            pthread_mutex_unlock(&g_tap_mutex);
            if (!any_active) return 0;

            AudioDeviceID def_out = default_audio_device(kAudioHardwarePropertyDefaultOutputDevice);
            if (def_out == kAudioObjectUnknown) return 0;
            CFStringRef uid = NULL;
            UInt32 u_sz = sizeof(uid);
            AudioObjectPropertyAddress uid_addr = {
                kAudioDevicePropertyDeviceUID,
                kAudioObjectPropertyScopeGlobal,
                kAudioObjectPropertyElementMain
            };
            if (AudioObjectGetPropertyData(def_out, &uid_addr, 0, NULL, &u_sz, &uid) != noErr || !uid) {
                return 0;
            }

            int32_t pids[MAX_AUDIO_TAP_SLOTS];
            float vols[MAX_AUDIO_TAP_SLOTS];
            uint8_t muted[MAX_AUDIO_TAP_SLOTS];
            int stale = 0;
            pthread_mutex_lock(&g_tap_mutex);
            for (int i = 0; i < MAX_AUDIO_TAP_SLOTS; i++) {
                AudioTapSlot *slot = &g_tap_slots[i];
                if (!slot->active || !slot->out_uid) continue;
                if (CFStringCompare(slot->out_uid, uid, 0) != kCFCompareEqualTo) {
                    pids[stale] = slot->pid;
                    vols[stale] = slot->requested_volume;
                    muted[stale] = slot->muted;
                    stale++;
                    destroy_tap_slot_locked(slot);
                }
            }
            pthread_mutex_unlock(&g_tap_mutex);
            CFRelease(uid);

            int rebound = 0;
            for (int i = 0; i < stale; i++) {
                // object_id 0 makes the setter translate the PID again.
                if (sp_set_app_audio_volume_native(pids[i], kAudioObjectUnknown, vols[i], muted[i])) {
                    rebound++;
                }
            }
            return rebound;
        }
    }
#endif
    return 0;
}

typedef struct {
    char app[64];
    char title[128];
    char artist[128];
    uint8_t playing;
    uint8_t valid;
} NowPlayingNativeC;

typedef void (*MRGetNowPlayingInfoFn)(dispatch_queue_t queue, void (^handler)(CFDictionaryRef info));
typedef void (*MRGetIsPlayingFn)(dispatch_queue_t queue, void (^handler)(Boolean isPlaying));

int sp_read_now_playing_mediaremote(NowPlayingNativeC *out) {
    if (!out) return 0;
    memset(out, 0, sizeof(*out));
    // macOS 15.4+ answers unentitled apps with nil, and every such call leaks
    // about 500 bytes inside MediaRemote.
    if (@available(macOS 15.4, *)) return 0;
    static void *mr_handle = NULL;
    static MRGetNowPlayingInfoFn fn_info = NULL;
    static MRGetIsPlayingFn fn_playing = NULL;
    static dispatch_once_t mr_once;
    dispatch_once(&mr_once, ^{
        mr_handle = dlopen("/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote", RTLD_LAZY);
        if (mr_handle) {
            fn_info = (MRGetNowPlayingInfoFn)dlsym(mr_handle, "MRMediaRemoteGetNowPlayingInfo");
            fn_playing = (MRGetIsPlayingFn)dlsym(mr_handle, "MRMediaRemoteGetNowPlayingApplicationIsPlaying");
        }
    });
    if (!fn_info || !fn_playing) return 0;

    @autoreleasepool {
        __block NSString *title = nil;
        __block NSString *artist = nil;
        __block NSString *appName = nil;
        __block uint8_t isPlaying = 0;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        dispatch_queue_t q = dispatch_get_global_queue(QOS_CLASS_UTILITY, 0);

        fn_info(q, ^(CFDictionaryRef info) {
            if (info) {
                NSDictionary *dict = (__bridge NSDictionary *)info;
                id t = dict[@"kMRMediaRemoteNowPlayingInfoTitle"];
                id a = dict[@"kMRMediaRemoteNowPlayingInfoArtist"];
                id app = dict[@"kMRMediaRemoteNowPlayingInfoClientPropertiesData"];
                (void)app;
                if ([t isKindOfClass:[NSString class]]) title = [t copy];
                if ([a isKindOfClass:[NSString class]]) artist = [a copy];
                NSNumber *rate = dict[@"kMRMediaRemoteNowPlayingInfoPlaybackRate"];
                if ([rate isKindOfClass:[NSNumber class]] && [rate doubleValue] > 0.0) {
                    isPlaying = 1;
                }
            }
            dispatch_semaphore_signal(sem);
        });
        if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 120 * NSEC_PER_MSEC)) != 0) {
            return 0;
        }
        if (!title || title.length == 0) return 0;

        dispatch_semaphore_t sem2 = dispatch_semaphore_create(0);
        fn_playing(q, ^(Boolean playing) {
            isPlaying = playing ? 1 : 0;
            dispatch_semaphore_signal(sem2);
        });
        dispatch_semaphore_wait(sem2, dispatch_time(DISPATCH_TIME_NOW, 80 * NSEC_PER_MSEC));

        snprintf(out->app, sizeof(out->app), "%s", appName ? [appName UTF8String] : "Now Playing");
        snprintf(out->title, sizeof(out->title), "%s", [title UTF8String]);
        if (artist) {
            snprintf(out->artist, sizeof(out->artist), "%s", [artist UTF8String]);
        }
        out->playing = isPlaying;
        out->valid = 1;
        return 1;
    }
}

int sp_is_any_mic_active_native(void) {
    AudioObjectPropertyAddress devsAddr = {
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &devsAddr, 0, NULL, &size) != noErr) {
        return -1;
    }
    if (size == 0) {
        return 0;
    }
    UInt32 count = size / (UInt32)sizeof(AudioDeviceID);
    AudioDeviceID *devs = (AudioDeviceID *)malloc(size);
    if (!devs) {
        return -1;
    }
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &devsAddr, 0, NULL, &size, devs) != noErr) {
        free(devs);
        return -1;
    }
    count = size / (UInt32)sizeof(AudioDeviceID);
    for (UInt32 i = 0; i < count; i++) {
        AudioDeviceID dev = devs[i];
        AudioObjectPropertyAddress streamAddr = {
            kAudioDevicePropertyStreamConfiguration,
            kAudioDevicePropertyScopeInput,
            kAudioObjectPropertyElementMain
        };
        UInt32 bufSize = 0;
        if (AudioObjectGetPropertyDataSize(dev, &streamAddr, 0, NULL, &bufSize) != noErr || bufSize == 0) {
            continue;
        }
        AudioBufferList *abl = (AudioBufferList *)malloc(bufSize);
        if (!abl) {
            continue;
        }
        UInt32 inputChannels = 0;
        if (AudioObjectGetPropertyData(dev, &streamAddr, 0, NULL, &bufSize, abl) == noErr) {
            for (UInt32 b = 0; b < abl->mNumberBuffers; b++) {
                inputChannels += abl->mBuffers[b].mNumberChannels;
            }
        }
        free(abl);
        if (inputChannels == 0) {
            continue;
        }
        AudioObjectPropertyAddress runAddr = {
            kAudioDevicePropertyDeviceIsRunningSomewhere,
            kAudioObjectPropertyScopeGlobal,
            kAudioObjectPropertyElementMain
        };
        UInt32 running = 0;
        UInt32 runSize = sizeof(running);
        if (AudioObjectGetPropertyData(dev, &runAddr, 0, NULL, &runSize, &running) == noErr && running != 0) {
            free(devs);
            return 1;
        }
    }
    free(devs);
    return 0;
}

static int is_any_camera_active(void) {
    int cmio_ok = 0;
    int iokit_ok = 0;

    CMIOObjectPropertyAddress devsAddr = {
        kCMIOHardwarePropertyDevices,
        kCMIOObjectPropertyScopeGlobal,
        kCMIOObjectPropertyElementMain
    };
    UInt32 size = 0;
    if (CMIOObjectGetPropertyDataSize(kCMIOObjectSystemObject, &devsAddr, 0, NULL, &size) == noErr) {
        cmio_ok = 1;
        if (size > 0) {
            CMIODeviceID *cdevs = (CMIODeviceID *)malloc(size);
            if (cdevs) {
                UInt32 outUsed = 0;
                if (CMIOObjectGetPropertyData(kCMIOObjectSystemObject, &devsAddr, 0, NULL, size, &outUsed, cdevs) == noErr) {
                    UInt32 count = outUsed / (UInt32)sizeof(CMIODeviceID);
                    for (UInt32 i = 0; i < count; i++) {
                        CMIOObjectPropertyAddress runAddr = {
                            kCMIODevicePropertyDeviceIsRunningSomewhere,
                            kCMIOObjectPropertyScopeGlobal,
                            kCMIOObjectPropertyElementMain
                        };
                        UInt32 running = 0;
                        UInt32 runUsed = 0;
                        if (CMIOObjectGetPropertyData(cdevs[i], &runAddr, 0, NULL, sizeof(running), &runUsed, &running) == noErr && running != 0) {
                            free(cdevs);
                            return 1;
                        }
                    }
                }
                free(cdevs);
            }
        }
    }

    const char *classes[2] = { "AppleH13CamIn", "AppleH16CamIn" };
    for (int c = 0; c < 2; c++) {
        CFMutableDictionaryRef matching = IOServiceMatching(classes[c]);
        if (!matching) {
            continue;
        }
        io_iterator_t iter = 0;
        if (IOServiceGetMatchingServices(kIOMainPortDefault, matching, &iter) == KERN_SUCCESS) {
            iokit_ok = 1;
            io_object_t svc = 0;
            while ((svc = IOIteratorNext(iter)) != 0) {
                CFTypeRef streaming = IORegistryEntryCreateCFProperty(svc, CFSTR("FrontCameraStreaming"), kCFAllocatorDefault, 0);
                if (streaming) {
                    int active = (CFGetTypeID(streaming) == CFBooleanGetTypeID() && CFBooleanGetValue((CFBooleanRef)streaming)) ? 1 : 0;
                    CFRelease(streaming);
                    if (active) {
                        IOObjectRelease(svc);
                        IOObjectRelease(iter);
                        return 1;
                    }
                }
                CFTypeRef camActive = IORegistryEntryCreateCFProperty(svc, CFSTR("FrontCameraActive"), kCFAllocatorDefault, 0);
                if (camActive) {
                    int active = (CFGetTypeID(camActive) == CFBooleanGetTypeID() && CFBooleanGetValue((CFBooleanRef)camActive)) ? 1 : 0;
                    CFRelease(camActive);
                    if (active) {
                        IOObjectRelease(svc);
                        IOObjectRelease(iter);
                        return 1;
                    }
                }
                IOObjectRelease(svc);
            }
            IOObjectRelease(iter);
        }
    }

    return (cmio_ok || iokit_ok) ? 0 : -1;
}

int sp_is_any_camera_active_native(void) {
    // CoreMediaIO autoreleases its device objects; Rust threads have no pool.
    @autoreleasepool {
        return is_any_camera_active();
    }
}

#ifndef SSTOP
#define SSTOP 4
#endif

typedef struct {
    uint32_t pid;
    uint32_t ppid;
    uint8_t is_stopped;
    uint64_t start_sec;
    uint64_t total_cpu_ns;
    uint64_t rss_kb;
    char comm[512];
} NativeUidProcC;

int sp_list_uid_processes_native(NativeUidProcC *out, int max_count) {
    if (!out || max_count <= 0) {
        return -1;
    }
    uid_t uid = getuid();
    int bytes = proc_listpids(PROC_UID_ONLY, (uint32_t)uid, NULL, 0);
    if (bytes < 0) {
        return -1;
    }
    if (bytes == 0) {
        return 0;
    }
    size_t cap_bytes = (size_t)bytes + sizeof(pid_t) * 32;
    pid_t *pids = (pid_t *)malloc(cap_bytes);
    if (!pids) {
        return -1;
    }
    int actual_bytes = proc_listpids(PROC_UID_ONLY, (uint32_t)uid, pids, (int)cap_bytes);
    if (actual_bytes <= 0) {
        free(pids);
        return (actual_bytes < 0) ? -1 : 0;
    }

    mach_timebase_info_data_t tb = { 1, 1 };
    if (mach_timebase_info(&tb) != KERN_SUCCESS || tb.denom == 0) {
        tb.numer = 1;
        tb.denom = 1;
    }

    int pid_count = actual_bytes / (int)sizeof(pid_t);
    int written = 0;
    for (int i = 0; i < pid_count && written < max_count; i++) {
        pid_t pid = pids[i];
        if (pid <= 0) {
            continue;
        }
        struct proc_bsdinfo bsd;
        if (proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &bsd, sizeof(bsd)) != (int)sizeof(bsd)) {
            continue;
        }
        struct proc_taskinfo task;
        if (proc_pidinfo(pid, PROC_PIDTASKINFO, 0, &task, sizeof(task)) != (int)sizeof(task)) {
            continue;
        }
        uint64_t raw_ticks = task.pti_total_user + task.pti_total_system;
        uint64_t cpu_ns = (raw_ticks / tb.denom) * tb.numer
            + ((raw_ticks % tb.denom) * tb.numer) / tb.denom;

        memset(&out[written], 0, sizeof(out[written]));
        out[written].pid = (uint32_t)pid;
        out[written].ppid = bsd.pbi_ppid;
        out[written].is_stopped = (bsd.pbi_status == SSTOP) ? 1 : 0;
        out[written].start_sec = (uint64_t)bsd.pbi_start_tvsec;
        out[written].total_cpu_ns = cpu_ns;
        out[written].rss_kb = (uint64_t)(task.pti_resident_size / 1024);

        char path[PROC_PIDPATHINFO_MAXSIZE];
        int plen = proc_pidpath(pid, path, sizeof(path));
        if (plen > 0) {
            snprintf(out[written].comm, sizeof(out[written].comm), "%s", path);
        } else {
            snprintf(out[written].comm, sizeof(out[written].comm), "%s", bsd.pbi_comm);
        }
        written++;
    }
    free(pids);
    return written;
}

typedef struct {
    char name[128];
    char device_type[32];
    uint8_t connected;
    uint8_t has_battery;
    uint8_t battery_percent;
    uint8_t has_rssi;
    int32_t rssi;
} NativeBluetoothDeviceC;

static const char *bt_device_type_name(uint32_t major, uint32_t minor) {
    switch (major) {
        case 1: return "Computer";
        case 2: return "Phone";
        case 4:
            switch (minor) {
                case 1: return "Headset";
                case 2: return "Handsfree";
                case 4: return "Microphone";
                case 5: return "Speaker";
                case 6: return "Headphones";
                case 7: return "Portable Audio";
                case 8: return "Car Audio";
                case 10: return "HiFi Audio";
                default: return "Audio";
            }
        case 5: {
            uint32_t low = minor & 0x0F;
            uint32_t high = minor & 0x30;
            if (low == 1 || low == 2) return "Gamepad";
            if (high == 0x10) return "Keyboard";
            if (high == 0x20) return "Mouse";
            if (high == 0x30) return "Keyboard/Mouse";
            return "Peripheral";
        }
        case 6: return "Imaging";
        case 7: return "Wearable";
        default: return "Bluetooth";
    }
}

static void normalize_bt_addr(const char *src, char *dst, size_t dst_sz) {
    size_t j = 0;
    for (size_t i = 0; src && src[i] && j + 1 < dst_sz; i++) {
        char c = src[i];
        if (c == ':' || c == '-') continue;
        if (c >= 'A' && c <= 'F') c = (char)(c - 'A' + 'a');
        dst[j++] = c;
    }
    dst[j] = '\0';
}

static int lookup_iokit_hid_bt_battery(const char *norm_addr) {
    if (!norm_addr || norm_addr[0] == '\0') return -1;
    io_iterator_t iter = 0;
    CFMutableDictionaryRef matching = IOServiceMatching("AppleDeviceManagementHIDEventService");
    if (!matching || IOServiceGetMatchingServices(kIOMainPortDefault, matching, &iter) != KERN_SUCCESS) {
        return -1;
    }
    int found = -1;
    io_object_t svc = 0;
    while ((svc = IOIteratorNext(iter)) != 0) {
        CFTypeRef addrRef = IORegistryEntryCreateCFProperty(svc, CFSTR("DeviceAddress"), kCFAllocatorDefault, 0);
        if (addrRef) {
            if (CFGetTypeID(addrRef) == CFStringGetTypeID()) {
                char buf[64] = {0};
                if (CFStringGetCString((CFStringRef)addrRef, buf, sizeof(buf), kCFStringEncodingUTF8)) {
                    char cand[64] = {0};
                    normalize_bt_addr(buf, cand, sizeof(cand));
                    if (strcmp(cand, norm_addr) == 0) {
                        CFTypeRef batRef = IORegistryEntryCreateCFProperty(svc, CFSTR("BatteryPercent"), kCFAllocatorDefault, 0);
                        if (batRef) {
                            int val = -1;
                            if (CFGetTypeID(batRef) == CFNumberGetTypeID() &&
                                CFNumberGetValue((CFNumberRef)batRef, kCFNumberIntType, &val) &&
                                val >= 0 && val <= 100) {
                                found = val;
                            }
                            CFRelease(batRef);
                        }
                    }
                }
            }
            CFRelease(addrRef);
        }
        IOObjectRelease(svc);
        if (found >= 0) break;
    }
    IOObjectRelease(iter);
    return found;
}

static uint8_t call_u8_sel(id obj, SEL sel) {
    if (!obj || !sel || ![obj respondsToSelector:sel]) return 0;
    IMP imp = [obj methodForSelector:sel];
    if (!imp) return 0;
    typedef uint8_t (*Fn)(id, SEL);
    return ((Fn)imp)(obj, sel);
}

static int8_t call_i8_sel(id obj, SEL sel) {
    if (!obj || !sel || ![obj respondsToSelector:sel]) return 0;
    IMP imp = [obj methodForSelector:sel];
    if (!imp) return 0;
    typedef int8_t (*Fn)(id, SEL);
    return ((Fn)imp)(obj, sel);
}

static uint32_t call_u32_sel(id obj, SEL sel) {
    if (!obj || !sel || ![obj respondsToSelector:sel]) return 0;
    IMP imp = [obj methodForSelector:sel];
    if (!imp) return 0;
    typedef uint32_t (*Fn)(id, SEL);
    return ((Fn)imp)(obj, sel);
}

static long call_long_sel(id obj, SEL sel) {
    if (!obj || !sel || ![obj respondsToSelector:sel]) return 0;
    IMP imp = [obj methodForSelector:sel];
    if (!imp) return 0;
    typedef long (*Fn)(id, SEL);
    return ((Fn)imp)(obj, sel);
}

int sp_list_bluetooth_devices_native(NativeBluetoothDeviceC *out, int max_count) {
    if (!out || max_count <= 0) return -1;
    @autoreleasepool {
        NSBundle *mainBundle = [NSBundle mainBundle];
        if (mainBundle && [mainBundle bundleIdentifier] != nil) {
            id desc = [mainBundle objectForInfoDictionaryKey:@"NSBluetoothAlwaysUsageDescription"];
            if (![desc isKindOfClass:[NSString class]] || [(NSString *)desc length] == 0) {
                return -1;
            }
        }
    }
    static void *bt_handle = NULL;
    static dispatch_once_t bt_once;
    dispatch_once(&bt_once, ^{
        bt_handle = dlopen("/System/Library/Frameworks/IOBluetooth.framework/IOBluetooth", RTLD_LAZY);
    });
    if (!bt_handle) return -1;

    @autoreleasepool {
        Class devCls = NSClassFromString(@"IOBluetoothDevice");
        SEL pairedSel = @selector(pairedDevices);
        if (!devCls || ![devCls respondsToSelector:pairedSel]) {
            return -1;
        }
        IMP pairedImp = [devCls methodForSelector:pairedSel];
        typedef NSArray *(*PairedFn)(id, SEL);
        NSArray *devs = ((PairedFn)pairedImp)(devCls, pairedSel);
        if (!devs) return 0;

        SEL nameSel = @selector(name);
        SEL addrSel = @selector(addressString);
        SEL connSel = @selector(isConnected);
        SEL majSel = @selector(deviceClassMajor);
        SEL minSel = @selector(deviceClassMinor);
        SEL rssiSel = @selector(RSSI);
        SEL batSingleSel = @selector(batteryPercentSingle);
        SEL batCombSel = @selector(batteryPercentCombined);
        SEL batLeftSel = @selector(batteryPercentLeft);
        SEL batRightSel = @selector(batteryPercentRight);
        SEL batHeadsetSel = @selector(headsetBattery);

        int written = 0;
        for (id dev in devs) {
            if (written >= max_count) break;
            NSString *nsName = nil;
            if ([dev respondsToSelector:nameSel]) {
                IMP imp = [dev methodForSelector:nameSel];
                typedef NSString *(*StrFn)(id, SEL);
                nsName = ((StrFn)imp)(dev, nameSel);
            }
            if (!nsName || nsName.length == 0) {
                if ([dev respondsToSelector:addrSel]) {
                    IMP imp = [dev methodForSelector:addrSel];
                    typedef NSString *(*StrFn)(id, SEL);
                    nsName = ((StrFn)imp)(dev, addrSel);
                }
            }
            if (!nsName || nsName.length == 0) continue;

            uint8_t connected = call_u8_sel(dev, connSel) ? 1 : 0;
            uint32_t major = call_u32_sel(dev, majSel);
            uint32_t minor = call_u32_sel(dev, minSel);
            const char *dtype = bt_device_type_name(major, minor);

            NativeBluetoothDeviceC item = {0};
            snprintf(item.name, sizeof(item.name), "%s", [nsName UTF8String]);
            snprintf(item.device_type, sizeof(item.device_type), "%s", dtype);
            item.connected = connected;

            if (connected) {
                int8_t rssi = call_i8_sel(dev, rssiSel);
                if (rssi < 0 && rssi != 127) {
                    item.has_rssi = 1;
                    item.rssi = (int32_t)rssi;
                }

                int bat = -1;
                if ([dev respondsToSelector:addrSel]) {
                    IMP imp = [dev methodForSelector:addrSel];
                    typedef NSString *(*StrFn)(id, SEL);
                    NSString *addr = ((StrFn)imp)(dev, addrSel);
                    if (addr && addr.length > 0) {
                        char norm[64] = {0};
                        normalize_bt_addr([addr UTF8String], norm, sizeof(norm));
                        bat = lookup_iokit_hid_bt_battery(norm);
                    }
                }
                if (bat < 0) {
                    uint8_t b = call_u8_sel(dev, batSingleSel);
                    if (b == 0 || b > 100) b = call_u8_sel(dev, batCombSel);
                    if (b == 0 || b > 100) b = call_u8_sel(dev, batLeftSel);
                    if (b == 0 || b > 100) b = call_u8_sel(dev, batRightSel);
                    if (b > 0 && b <= 100) {
                        bat = (int)b;
                    } else {
                        long hb = call_long_sel(dev, batHeadsetSel);
                        if (hb > 0 && hb <= 100) bat = (int)hb;
                    }
                }
                if (bat >= 0 && bat <= 100) {
                    item.has_battery = 1;
                    item.battery_percent = (uint8_t)bat;
                }
            }

            out[written++] = item;
        }
        return written;
    }
}

static int is_tunnel_proc_name(const char *name) {
    return strcmp(name, "ssh") == 0
        || strcmp(name, "cloudflared") == 0
        || strcmp(name, "ngrok") == 0
        || strcmp(name, "kubectl") == 0
        || strcmp(name, "tailscale") == 0;
}

static int read_proc_args_line(pid_t pid, char *out, size_t out_sz) {
    int mib[3] = { CTL_KERN, KERN_PROCARGS2, pid };
    size_t len = 0;
    if (sysctl(mib, 3, NULL, &len, NULL, 0) != 0 || len < sizeof(int) + 2) {
        return 0;
    }
    // A short buffer makes the kernel drop the start (argc, argv), so allow ARG_MAX.
    if (len > 1048576) len = 1048576;
    char *buf = (char *)malloc(len);
    if (!buf) return 0;
    if (sysctl(mib, 3, buf, &len, NULL, 0) != 0 || len < sizeof(int) + 2) {
        free(buf);
        return 0;
    }

    int argc = 0;
    memcpy(&argc, buf, sizeof(int));
    if (argc <= 0 || argc > 256) {
        free(buf);
        return 0;
    }

    const char *end = buf + len;
    const char *p = buf + sizeof(int);
    // Skip exec_path and trailing NUL padding before argv[0].
    while (p < end && *p != '\0') p++;
    while (p < end && *p == '\0') p++;
    if (p >= end) {
        free(buf);
        return 0;
    }

    int pos = snprintf(out, out_sz, "%d", (int)pid);
    if (pos < 0 || (size_t)pos >= out_sz) {
        free(buf);
        return 0;
    }
    int parsed = 0;
    while (p < end && parsed < argc) {
        size_t alen = strnlen(p, (size_t)(end - p));
        if (alen > 0) {
            int n = snprintf(out + pos, out_sz - (size_t)pos, " %.*s", (int)alen, p);
            if (n < 0 || (size_t)(pos + n) >= out_sz) break;
            pos += n;
        }
        p += alen;
        if (p < end && *p == '\0') p++;
        parsed++;
    }
    free(buf);
    return parsed > 0 ? pos : 0;
}

int sp_list_tunnel_process_args_native(char *out, int max_bytes) {
    if (!out || max_bytes <= 1) return -1;
    out[0] = '\0';

    int bytes = proc_listpids(PROC_ALL_PIDS, 0, NULL, 0);
    if (bytes < 0) return -1;
    if (bytes == 0) return 0;

    size_t cap_bytes = (size_t)bytes + sizeof(pid_t) * 32;
    pid_t *pids = (pid_t *)malloc(cap_bytes);
    if (!pids) return -1;
    int actual_bytes = proc_listpids(PROC_ALL_PIDS, 0, pids, (int)cap_bytes);
    if (actual_bytes <= 0) {
        free(pids);
        return (actual_bytes < 0) ? -1 : 0;
    }

    int count = actual_bytes / (int)sizeof(pid_t);
    int written = 0;
    char name[64];
    char line[2048];
    for (int i = 0; i < count; i++) {
        pid_t pid = pids[i];
        if (pid <= 0) continue;
        name[0] = '\0';
        if (proc_name((int)pid, name, sizeof(name)) <= 0) continue;
        if (!is_tunnel_proc_name(name)) continue;

        int n = read_proc_args_line(pid, line, sizeof(line));
        if (n <= 0) continue;
        if (written + n + 2 > max_bytes) break;
        memcpy(out + written, line, (size_t)n);
        written += n;
        out[written++] = '\n';
    }
    out[written] = '\0';
    free(pids);
    return written;
}

typedef struct {
    uint8_t dark_mode;
    uint8_t show_hidden_files;
    uint8_t show_desktop_icons;
    uint8_t valid;
} NativeQuickSwitchC;

static int cf_pref_bool(CFPropertyListRef val, int default_val) {
    if (!val) return default_val;
    CFTypeID tid = CFGetTypeID(val);
    if (tid == CFBooleanGetTypeID()) {
        return CFBooleanGetValue((CFBooleanRef)val) ? 1 : 0;
    }
    if (tid == CFNumberGetTypeID()) {
        int n = 0;
        if (CFNumberGetValue((CFNumberRef)val, kCFNumberIntType, &n)) {
            return n != 0 ? 1 : 0;
        }
    }
    if (tid == CFStringGetTypeID()) {
        NSString *s = [(__bridge NSString *)val stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
        if ([s caseInsensitiveCompare:@"1"] == NSOrderedSame ||
            [s caseInsensitiveCompare:@"true"] == NSOrderedSame ||
            [s caseInsensitiveCompare:@"yes"] == NSOrderedSame) {
            return 1;
        }
        if ([s caseInsensitiveCompare:@"0"] == NSOrderedSame ||
            [s caseInsensitiveCompare:@"false"] == NSOrderedSame ||
            [s caseInsensitiveCompare:@"no"] == NSOrderedSame) {
            return 0;
        }
    }
    return default_val;
}

int sp_read_quick_switch_state_native(NativeQuickSwitchC *out) {
    if (!out) return 0;
    memset(out, 0, sizeof(*out));
    @autoreleasepool {
        CFPreferencesAppSynchronize(kCFPreferencesAnyApplication);
        CFPropertyListRef style = CFPreferencesCopyAppValue(CFSTR("AppleInterfaceStyle"), kCFPreferencesAnyApplication);
        if (style) {
            if (CFGetTypeID(style) == CFStringGetTypeID()) {
                NSString *s = [(__bridge NSString *)style stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
                if ([s caseInsensitiveCompare:@"Dark"] == NSOrderedSame) {
                    out->dark_mode = 1;
                }
            }
            CFRelease(style);
        }

        CFStringRef finderDomain = CFSTR("com.apple.finder");
        CFPreferencesAppSynchronize(finderDomain);

        CFPropertyListRef hidden = CFPreferencesCopyAppValue(CFSTR("AppleShowAllFiles"), finderDomain);
        out->show_hidden_files = (uint8_t)cf_pref_bool(hidden, 0);
        if (hidden) CFRelease(hidden);

        CFPropertyListRef desktop = CFPreferencesCopyAppValue(CFSTR("CreateDesktop"), finderDomain);
        out->show_desktop_icons = (uint8_t)cf_pref_bool(desktop, 1);
        if (desktop) CFRelease(desktop);

        out->valid = 1;
        return 1;
    }
}

typedef struct {
    uint32_t pid;
    uint32_t created_for_pid;
    uint8_t is_audio_in;
    char process_name[128];
    char assertion_type[64];
    char reason[256];
} NativeSleepAssertionC;

static void sp_copy_nsstring(char *dst, size_t cap, id val) {
    if (!dst || cap == 0) return;
    dst[0] = '\0';
    if (![val isKindOfClass:[NSString class]]) return;
    const char *utf8 = [(NSString *)val UTF8String];
    if (!utf8) return;
    strlcpy(dst, utf8, cap);
}

static int sp_value_has_audio_in(id val) {
    if ([val isKindOfClass:[NSString class]]) {
        NSString *s = (NSString *)val;
        return ([s rangeOfString:@"audio-in"].location != NSNotFound
                || [s rangeOfString:@"BuiltInMicrophoneDevice"].location != NSNotFound) ? 1 : 0;
    }
    if ([val isKindOfClass:[NSArray class]]) {
        for (id item in (NSArray *)val) {
            if ([item isKindOfClass:[NSString class]]) {
                NSString *s = (NSString *)item;
                if ([s rangeOfString:@"audio-in"].location != NSNotFound
                    || [s rangeOfString:@"BuiltInMicrophoneDevice"].location != NSNotFound) {
                    return 1;
                }
            }
        }
    }
    return 0;
}

int sp_list_sleep_assertions_native(NativeSleepAssertionC *out, int max_count) {
    if (!out || max_count <= 0) return -1;
    CFDictionaryRef byProc = NULL;
    if (IOPMCopyAssertionsByProcess(&byProc) != kIOReturnSuccess || !byProc) {
        return -1;
    }

    int count = 0;
    @autoreleasepool {
        NSDictionary *dict = (__bridge NSDictionary *)byProc;
        NSArray *sortedKeys = [[dict allKeys] sortedArrayUsingComparator:^NSComparisonResult(id a, id b) {
            uint32_t pa = [a isKindOfClass:[NSNumber class]] ? [(NSNumber *)a unsignedIntValue] : 0;
            uint32_t pb = [b isKindOfClass:[NSNumber class]] ? [(NSNumber *)b unsignedIntValue] : 0;
            if (pa < pb) return NSOrderedAscending;
            if (pa > pb) return NSOrderedDescending;
            return NSOrderedSame;
        }];

        for (id pidKey in sortedKeys) {
            if (![pidKey isKindOfClass:[NSNumber class]]) continue;
            uint32_t pid = [(NSNumber *)pidKey unsignedIntValue];
            id rawArr = dict[pidKey];
            if (![rawArr isKindOfClass:[NSArray class]]) continue;

            char procFallback[128] = {0};
            proc_name((int)pid, procFallback, sizeof(procFallback));

            for (id item in (NSArray *)rawArr) {
                if (count >= max_count) break;
                if (![item isKindOfClass:[NSDictionary class]]) continue;
                NSDictionary *a = (NSDictionary *)item;

                NativeSleepAssertionC entry;
                memset(&entry, 0, sizeof(entry));
                entry.pid = pid;

                id assertType = a[@"AssertType"];
                if (![assertType isKindOfClass:[NSString class]] || [(NSString *)assertType length] == 0) {
                    assertType = a[@"AssertionTrueType"];
                }
                sp_copy_nsstring(entry.assertion_type, sizeof(entry.assertion_type), assertType);

                id assertName = a[@"AssertName"];
                sp_copy_nsstring(entry.reason, sizeof(entry.reason), assertName);
                if (entry.reason[0] == '\0') {
                    strlcpy(entry.reason, entry.assertion_type, sizeof(entry.reason));
                }

                sp_copy_nsstring(entry.process_name, sizeof(entry.process_name), a[@"Process Name"]);
                if (entry.process_name[0] == '\0') {
                    if (procFallback[0] != '\0') {
                        strlcpy(entry.process_name, procFallback, sizeof(entry.process_name));
                    } else {
                        snprintf(entry.process_name, sizeof(entry.process_name), "pid-%u", pid);
                    }
                }

                id behalf = a[@"AssertionOnBehalfOfPID"];
                if (![behalf isKindOfClass:[NSNumber class]]) {
                    behalf = a[@"CreatedForPID"];
                }
                if ([behalf isKindOfClass:[NSNumber class]]) {
                    long long cpid = [(NSNumber *)behalf longLongValue];
                    if (cpid > 0 && cpid <= UINT32_MAX) {
                        entry.created_for_pid = (uint32_t)cpid;
                    }
                }

                if (sp_value_has_audio_in(a[@"ResourcesUsed"])
                    || sp_value_has_audio_in(a[@"Resources"])
                    || sp_value_has_audio_in(a[@"AssertName"])
                    || sp_value_has_audio_in(a[@"AssertDetails"])) {
                    entry.is_audio_in = 1;
                }

                out[count++] = entry;
            }
            if (count >= max_count) break;
        }
    }

    CFRelease(byProc);
    return count;
}

int sp_is_display_asleep_or_locked(void) {
    if (CGDisplayIsAsleep(CGMainDisplayID())) {
        return 1;
    }
    CFDictionaryRef session = CGSessionCopyCurrentDictionary();
    if (!session) {
        return 0;
    }
    CFTypeRef val = CFDictionaryGetValue(session, CFSTR("CGSSessionScreenIsLocked"));
    int locked =
        (val && CFGetTypeID(val) == CFBooleanGetTypeID() && CFBooleanGetValue((CFBooleanRef)val))
            ? 1
            : 0;
    CFRelease(session);
    return locked;
}

void sp_release_heap_pressure(void) {
    malloc_zone_pressure_relief(NULL, 0);
}

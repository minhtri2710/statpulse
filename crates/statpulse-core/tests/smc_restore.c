/*
 * Native regression fixture for src/smc/smc.c fan restore logic.
 *
 * Compiled with -DIOConnectCallStructMethod=statpulse_fixture_smc so every SMC
 * transport call is answered by the synthetic firmware model below. No IOKit
 * user client is ever opened: the fixture implements the exact SDK signature
 * and fills in the SMCKeyData output struct the way AppleSMC would.
 */

#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <IOKit/IOKitLib.h>
#include "../src/smc/smc.h"

int statpulse_fixture_usleep(useconds_t usec)
{
    (void)usec;
    return 0;
}

/* Firmware model knobs */
static int mode_value = 1;      /* current F0Md value: 0=AUTO 1=MANUAL 3=SYSTEM */
static int f1_mode_value = 1;   /* independent F1Md value */
static int mode_present = 1;
static int f1_mode_present = 1;
static int f1_mode_apply_write = 1;
static int f1_mode_reject_write = 0;
static int mode_reject_write = 0;   /* firmware returns 0x82 on mode write */
static int mode_apply_write = 1;    /* whether accepted writes actually stick */
static int mode_probe_transport_fail = 0; /* transport error on F0Md keyinfo */
static int mode_read_fail = 0;      /* transport error on F0Md READ_BYTES */
static int ftst_present = 0;
static int ftst_reject_write = 0;
static int fnum_value = 1;
static int fnum_size = 1;
static int fnum_count = -1; /* explicit FNum byte value, -1 = use fnum_value */
static int truncate_read_reply = 0;
static int ftst_value = 1;
static int chte_present = 0;
static int chte_size = 4;
static int chte_reject_write = 0;
static UInt8 chte_bytes[4] = {0, 0, 0, 0};
static int ch0b_present = 0;
static int ch0c_present = 0;
static int ch0b_reject_write = 0;
static UInt8 ch0b_value = 0;
static int chte_reads_until_fail = -1;
static int chte_writes = 0;
static UInt8 ch0c_value = 0;

static int mode_writes = 0;
static int ftst_writes = 0;
static int keyinfo_calls = 0;
static int read_bytes_calls = 0;

static UInt32 fourcc(const char *s)
{
    return ((UInt32)s[0] << 24) | ((UInt32)s[1] << 16) | ((UInt32)s[2] << 8) | (UInt32)s[3];
}

static void reset_model(void)
{
    mode_value = 1;
    f1_mode_value = 1;
    mode_present = 1;
    f1_mode_present = 1;
    f1_mode_apply_write = 1;
    f1_mode_reject_write = 0;
    mode_reject_write = 0;
    mode_apply_write = 1;
    mode_probe_transport_fail = 0;
    mode_read_fail = 0;
    ftst_present = 0;
    ftst_reject_write = 0;
    fnum_value = 1;
    fnum_size = 1;
    fnum_count = -1;
    truncate_read_reply = 0;
    ftst_value = 1;
    chte_present = 0;
    chte_size = 4;
    chte_reject_write = 0;
    memset(chte_bytes, 0, sizeof(chte_bytes));
    chte_reads_until_fail = -1;
    chte_writes = 0;
    ch0b_present = 0;
    ch0c_present = 0;
    ch0b_reject_write = 0;
    ch0b_value = 0;
    ch0c_value = 0;
    mode_writes = 0;
    ftst_writes = 0;
    keyinfo_calls = 0;
    read_bytes_calls = 0;
    SMCClearKeyInfoCache();
}

kern_return_t statpulse_fixture_smc(io_connect_t connection,
                                    uint32_t selector,
                                    const void *inputStruct,
                                    size_t inputStructCnt,
                                    void *outputStruct,
                                    size_t *outputStructCnt)
{
    const SMCKeyData_t *in = (const SMCKeyData_t *)inputStruct;
    SMCKeyData_t *out = (SMCKeyData_t *)outputStruct;
    (void)connection;
    (void)inputStructCnt;

    if (selector != KERNEL_INDEX_SMC)
        return kIOReturnError;

    memset(out, 0, sizeof(*out));
    *outputStructCnt = sizeof(*out);

    if (in->data8 == SMC_CMD_READ_KEYINFO)
    {
        keyinfo_calls++;
        if ((in->key == fourcc("F0Md") || in->key == fourcc("F0md")) && mode_probe_transport_fail)
            return kIOReturnError;
        if (in->key == fourcc("F0Md") || in->key == fourcc("F0md"))
        {
            if (!mode_present)
            {
                out->result = (char)0x84;
                return kIOReturnSuccess;
            }
            out->keyInfo.dataSize = 1;
            out->keyInfo.dataType = fourcc("ui8 ");
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("F1Md") || in->key == fourcc("F1md"))
        {
            if (!f1_mode_present)
            {
                out->result = (char)0x84;
                return kIOReturnSuccess;
            }
            out->keyInfo.dataSize = 1;
            out->keyInfo.dataType = fourcc("ui8 ");
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("Ftst"))
        {
            if (!ftst_present)
            {
                out->result = (char)0x84;
                return kIOReturnSuccess;
            }
            out->keyInfo.dataSize = 1;
            out->keyInfo.dataType = fourcc("ui8 ");
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("FNum"))
        {
            out->keyInfo.dataSize = fnum_size;
            out->keyInfo.dataType = fourcc("ui8 ");
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("CHTE"))
        {
            if (!chte_present)
            {
                out->result = (char)0x84;
                return kIOReturnSuccess;
            }
            out->keyInfo.dataSize = chte_size;
            out->keyInfo.dataType = fourcc("ui32");
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("CH0B"))
        {
            if (!ch0b_present)
            {
                out->result = (char)0x84;
                return kIOReturnSuccess;
            }
            out->keyInfo.dataSize = 1;
            out->keyInfo.dataType = fourcc("hex_");
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("CH0C"))
        {
            if (!ch0c_present)
            {
                out->result = (char)0x84;
                return kIOReturnSuccess;
            }
            out->keyInfo.dataSize = 1;
            out->keyInfo.dataType = fourcc("hex_");
            return kIOReturnSuccess;
        }
        out->result = (char)0x84;
        return kIOReturnSuccess;
    }

    if (in->data8 == SMC_CMD_READ_BYTES)
    {
        read_bytes_calls++;
        if (in->key == fourcc("F0Md") || in->key == fourcc("F0md"))
        {
            if (mode_read_fail)
                return kIOReturnError;
            if (truncate_read_reply)
            {
                *outputStructCnt = offsetof(SMCKeyData_t, bytes);
                out->result = 0;
                return kIOReturnSuccess;
            }
            out->bytes[0] = (UInt8)mode_value;
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("F1Md") || in->key == fourcc("F1md"))
        {
            out->bytes[0] = (UInt8)f1_mode_value;
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("FNum"))
        {
            out->bytes[0] = (UInt8)(fnum_count >= 0 ? fnum_count : fnum_value);
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("Ftst"))
        {
            out->bytes[0] = (UInt8)ftst_value;
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("CHTE"))
        {
            if (!chte_present)
            {
                out->result = (char)0x84;
                return kIOReturnSuccess;
            }
            if (chte_reads_until_fail == 0)
                return kIOReturnError;
            if (chte_reads_until_fail > 0)
                chte_reads_until_fail--;
            memcpy(out->bytes, chte_bytes, 4);
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("CH0B"))
        {
            if (!ch0b_present)
            {
                out->result = (char)0x84;
                return kIOReturnSuccess;
            }
            out->bytes[0] = ch0b_value;
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("CH0C"))
        {
            if (!ch0c_present)
            {
                out->result = (char)0x84;
                return kIOReturnSuccess;
            }
            out->bytes[0] = ch0c_value;
            return kIOReturnSuccess;
        }
        out->result = (char)0x84;
        return kIOReturnSuccess;
    }

    if (in->data8 == SMC_CMD_WRITE_BYTES)
    {
        if (in->key == fourcc("F0Md") || in->key == fourcc("F0md"))
        {
            mode_writes++;
            if (mode_reject_write)
            {
                out->result = (char)0x82;
                return kIOReturnSuccess;
            }
            if (mode_apply_write)
                mode_value = in->bytes[0];
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("F1Md") || in->key == fourcc("F1md"))
        {
            mode_writes++;
            if (f1_mode_reject_write)
            {
                out->result = (char)0x82;
                return kIOReturnSuccess;
            }
            if (f1_mode_apply_write)
                f1_mode_value = in->bytes[0];
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("Ftst"))
        {
            ftst_writes++;
            if (ftst_reject_write)
            {
                out->result = (char)0x82;
                return kIOReturnSuccess;
            }
            ftst_value = in->bytes[0];
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("CHTE"))
        {
            chte_writes++;
            if (chte_reject_write)
            {
                out->result = (char)0x82;
                return kIOReturnSuccess;
            }
            memcpy(chte_bytes, in->bytes, 4);
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("CH0B"))
        {
            if (ch0b_reject_write)
            {
                out->result = (char)0x82;
                return kIOReturnSuccess;
            }
            ch0b_value = in->bytes[0];
            return kIOReturnSuccess;
        }
        if (in->key == fourcc("CH0C"))
        {
            ch0c_value = in->bytes[0];
            return kIOReturnSuccess;
        }
        out->result = (char)0x84;
        return kIOReturnSuccess;
    }

    return kIOReturnError;
}

static int failures = 0;

static void check(const char *name, int condition)
{
    if (condition)
    {
        printf("ok: %s\n", name);
    }
    else
    {
        printf("FAIL: %s\n", name);
        failures++;
    }
}

int main(void)
{
    /* Mode write accepted, applied, readback system-owned: success. */
    reset_model();
    check("confirmed write restores auto",
          setFanAuto(0, 0) == kIOReturnSuccess && mode_value == 0);

    /* Firmware rejects the write at the result byte despite OK transport. */
    reset_model();
    mode_reject_write = 1;
    check("firmware-rejected write fails", setFanAuto(0, 0) != kIOReturnSuccess);

    /* Transport ok, write accepted, but readback still manual. */
    reset_model();
    mode_apply_write = 0;
    check("manual readback after write fails", setFanAuto(0, 0) != kIOReturnSuccess);

    /* Missing mode key: cannot confirm -> error. */
    reset_model();
    mode_present = 0;
    check("missing mode key fails", setFanAuto(0, 0) != kIOReturnSuccess);

    /* Transient key-read error fails this attempt but must not poison the
     * casing cache: a retry after recovery succeeds. */
    reset_model();
    mode_read_fail = 1;
    check("transient mode read error fails", setFanAuto(0, 0) != kIOReturnSuccess);
    mode_read_fail = 0;
    check("retry after transient error succeeds",
          setFanAuto(0, 0) == kIOReturnSuccess && mode_value == 0);

    /* Transient transport failure on the casing probe: fails, then retries. */
    reset_model();
    mode_probe_transport_fail = 1;
    check("transient probe error fails", setFanAuto(0, 0) != kIOReturnSuccess);
    mode_probe_transport_fail = 0;
    check("retry after probe error succeeds",
          setFanAuto(0, 0) == kIOReturnSuccess);

    /* Already system-owned: no write issued at all. */
    reset_model();
    mode_value = 0;
    check("auto mode needs no write",
          setFanAuto(0, 0) == kIOReturnSuccess && mode_writes == 0);
    mode_value = 3;
    check("system mode needs no write",
          setFanAuto(0, 0) == kIOReturnSuccess && mode_writes == 0);

    /* Ftst present: clear is attempted and honored. */
    reset_model();
    ftst_present = 1;
    check("present ftst is cleared",
          setFanAuto(0, 0) == kIOReturnSuccess && ftst_writes == 1 && ftst_value == 0);

    /* Ftst present but rejecting its clear: error propagates. */
    reset_model();
    ftst_present = 1;
    ftst_reject_write = 1;
    check("ftst clear failure propagates", setFanAuto(0, 0) != kIOReturnSuccess);

    /* Truncated READ_BYTES reply: transport ok, result 0, but no mode data
     * delivered. Cannot confirm auto -> setFanAuto fails. */
    reset_model();
    truncate_read_reply = 1;
    check("truncated read reply fails", setFanAuto(0, 0) != kIOReturnSuccess);

    /* getFanCount: 0 is a real answer, malformed read is -1. */
    reset_model();
    fnum_value = 0;
    check("zero fan count is a real value", getFanCount(0) == 0);
    SMCClearKeyInfoCache();
    fnum_size = 0;
    check("malformed fan count is -1", getFanCount(0) == -1);
    SMCClearKeyInfoCache();
    fnum_size = 8;
    check("oversized fan count is -1", getFanCount(0) == -1);
    SMCClearKeyInfoCache();
    fnum_size = 1;
    fnum_count = 42;
    check("unaddressable fan count is -1", getFanCount(0) == -1);
    fnum_count = 2;
    check("bounded fan count decodes", getFanCount(0) == 2);

    /* setAllFansAuto: both manual fans written once and read back. */
    reset_model();
    fnum_count = 2;
    check("all fans restored together",
          setAllFansAuto(0) == kIOReturnSuccess && mode_value == 0
              && f1_mode_value == 0 && mode_writes == 2);

    /* First fan rejects the write: second still restored, Ftst cleared once,
     * and the failure propagates. */
    reset_model();
    fnum_count = 2;
    mode_reject_write = 1;
    ftst_present = 1;
    check("rejected fan does not stop the rest",
          setAllFansAuto(0) != kIOReturnSuccess && f1_mode_value == 0
              && ftst_writes == 1 && ftst_value == 0);

    /* Second fan accepts the write but stays manual on readback: fails while
     * the first fan is still restored. */
    reset_model();
    fnum_count = 2;
    f1_mode_apply_write = 0;
    check("stuck second fan fails",
          setAllFansAuto(0) != kIOReturnSuccess && mode_value == 0
              && f1_mode_value == 1);

    /* Zero declared fans is a real answer: success with no mode or Ftst
     * probes at all. */
    reset_model();
    fnum_count = 0;
    check("zero fans succeeds without probing",
          setAllFansAuto(0) == kIOReturnSuccess && mode_writes == 0
              && ftst_writes == 0);

    /* Malformed fan count fails before any restore work. */
    reset_model();
    fnum_size = 8;
    check("malformed fan count fails restore",
          setAllFansAuto(0) != kIOReturnSuccess && mode_writes == 0);

    /* KeyInfo cache: two consecutive reads of the same key issue one KEYINFO
     * call and two READ_BYTES calls. */
    reset_model();
    fnum_count = 2;
    {
        SMCVal_t v1, v2;
        check("keyinfo is cached across repeated reads",
              SMCReadKey("FNum", &v1, 0) == kIOReturnSuccess
                  && SMCReadKey("FNum", &v2, 0) == kIOReturnSuccess
                  && keyinfo_calls == 1
                  && read_bytes_calls == 2);
    }

    /* Charge control: unsupported when neither CHTE nor CH0B exists or when zero-size placeholder. */
    reset_model();
    check("charge control unsupported when keys absent",
          probeChargeControl(0) == 0 && readBatteryChargingEnabled(0) == -1
              && setBatteryChargingEnabled(0, 0) == kIOReturnUnsupported);
    reset_model();
    chte_present = 1;
    chte_size = 0;
    check("zero-size CHTE placeholder is rejected", probeChargeControl(0) == 0);

    /* Charge control: CHTE 4-byte inhibit & restore with readback verification. */
    reset_model();
    chte_present = 1;
    chte_size = 4;
    check("chte probes as backend 1", probeChargeControl(0) == 1 && readBatteryChargingEnabled(0) == 1);
    check("chte inhibits and restores charging",
          setBatteryChargingEnabled(0, 0) == kIOReturnSuccess
              && readBatteryChargingEnabled(0) == 0
              && chte_bytes[0] == 1
              && setBatteryChargingEnabled(1, 0) == kIOReturnSuccess
              && readBatteryChargingEnabled(0) == 1
              && chte_bytes[0] == 0);
    chte_reject_write = 1;
    check("chte firmware rejection fails", setBatteryChargingEnabled(0, 0) != kIOReturnSuccess);

    /* Charge control: CH0B/CH0C 1-byte fallback. */
    reset_model();
    ch0b_present = 1;
    ch0c_present = 1;
    check("ch0b probes as backend 2", probeChargeControl(0) == 2 && readBatteryChargingEnabled(0) == 1);
    check("ch0b/ch0c inhibit and restore charging",
          setBatteryChargingEnabled(0, 0) == kIOReturnSuccess
              && readBatteryChargingEnabled(0) == 0
              && ch0b_value == 0x02
              && ch0c_value == 0x02
              && setBatteryChargingEnabled(1, 0) == kIOReturnSuccess
              && readBatteryChargingEnabled(0) == 1
              && ch0b_value == 0x00
              && ch0c_value == 0x00);

    /* A held inhibit is confirmed by reading it back, not rewritten. */
    reset_model();
    chte_present = 1;
    check("first inhibit writes once",
          setBatteryChargingEnabled(0, 0) == kIOReturnSuccess && chte_writes == 1);
    read_bytes_calls = 0;
    check("re-asserted inhibit is confirmed without a write",
          setBatteryChargingEnabled(0, 0) == kIOReturnSuccess && chte_writes == 1);
    printf("re-assert reads: %d\n", read_bytes_calls);
    chte_bytes[0] = 0;
    check("inhibit lost behind our back is written again",
          setBatteryChargingEnabled(0, 0) == kIOReturnSuccess && chte_writes == 2
              && chte_bytes[0] == 1);

    /* An unreadable key must not confirm the restore of our own inhibit, even
     * when the other backend's key is readable and says "enabled". */
    ch0b_present = 1;
    chte_reads_until_fail = 0;
    check("unreadable inhibit cannot confirm a charging restore",
          restoreBatteryCharging(0) != kIOReturnSuccess && chte_bytes[0] == 1);
    chte_reads_until_fail = -1;
    check("charging restore succeeds once readable",
          restoreBatteryCharging(0) == kIOReturnSuccess && chte_bytes[0] == 0);
    chte_writes = 0;
    check("enabled charging needs no restore write",
          restoreBatteryCharging(0) == kIOReturnSuccess && chte_writes == 0);

    /* A previous process's inhibit is restored too. */
    chte_bytes[0] = 1;
    check("inherited inhibit is restored",
          restoreBatteryCharging(0) == kIOReturnSuccess && chte_bytes[0] == 0);

    /* The probe reads CHTE, then the readback fails: CH0B must not confirm. */
    reset_model();
    chte_present = 1;
    ch0b_present = 1;
    (void)setBatteryChargingEnabled(0, 0);
    chte_reads_until_fail = 1;
    check("readback lost after the probe cannot confirm a restore",
          restoreBatteryCharging(0) != kIOReturnSuccess || chte_bytes[0] == 0);
    chte_reads_until_fail = -1;
    check("lost readback is recoverable",
          restoreBatteryCharging(0) == kIOReturnSuccess && chte_bytes[0] == 0);

    /* CHTE failing at any later read of a sequence must not let CH0B, which
     * says "enabled", confirm on its behalf. */
    for (int reads = 0; reads < 4; reads++)
    {
        reset_model();
        chte_present = 1;
        ch0b_present = 1;
        check("inhibit before a flaky restore",
              setBatteryChargingEnabled(0, 0) == kIOReturnSuccess);
        chte_reads_until_fail = reads;
        kern_return_t restored = restoreBatteryCharging(0);
        check("flaky restore succeeds only if charging is on",
              restored != kIOReturnSuccess || chte_bytes[0] == 0);
        chte_reads_until_fail = -1;
        check("flaky restore is recoverable",
              restoreBatteryCharging(0) == kIOReturnSuccess && chte_bytes[0] == 0);

        /* Same for an inhibit: a failed one must stay armed for recovery. */
        chte_reads_until_fail = reads;
        (void)setBatteryChargingEnabled(0, 0);
        int inhibited = chte_bytes[0] == 1;
        chte_reads_until_fail = 0;
        check("flaky inhibit stays armed while unreadable",
              !inhibited || restoreBatteryCharging(0) != kIOReturnSuccess);
        chte_reads_until_fail = -1;
        check("flaky inhibit is recoverable",
              restoreBatteryCharging(0) == kIOReturnSuccess && chte_bytes[0] == 0
                  && ch0b_value == 0);
    }

    /* No charge-control keys: nothing to restore. */
    reset_model();
    check("unsupported charge control needs no restore",
          restoreBatteryCharging(0) == kIOReturnSuccess);

    if (failures)
    {
        printf("%d fixture checks failed\n", failures);
        return 1;
    }
    printf("all fixture checks passed\n");
    return 0;
}

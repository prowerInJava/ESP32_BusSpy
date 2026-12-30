#include "bstp_link.h"
#include "clock_sync.h"
#include "esp_app_desc.h"
#include "esp_mac.h"

#include <stdio.h>
#include <string.h>

#include "driver/uart.h"
#include "esp_check.h"
#include "esp_log.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "esp_heap_caps.h"
#include "soc/rtc_cntl_reg.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/stream_buffer.h"
#include "freertos/task.h"

#include "clock_ref.h"
#include "oled.h"
#include "rgb_status.h"
#include "usb_link.h"
#include "wifi_portal.h"
#define BSTP_MAGIC 0x50545342u
#define BSTP_VERSION 1
#if CONFIG_BUSSPY_HW_SINGLE_MCP
#define HW_VERSION "BSP-HW-0.1.0"
#define HW_PROFILE "ESP32-S3 + 1x MCP2518FD (single CAN-FD)"
#else
#define HW_VERSION "BSP-HW-0.2.0"
#define HW_PROFILE "ESP32-S3 + 2x MCP2518FD (dual CAN-FD)"
#endif
#define BSTP_UART UART_NUM_0
#define BSTP_BAUD 115200
#define BSTP_BUF_SIZE 1024
#define BSTP_MAX_PAYLOAD 512

#define MSG_HELLO 0x01
#define MSG_CFG_SET 0x02
#define MSG_CFG_GET 0x03
#define MSG_GET_DEVICE_INFO 0x04
#define MSG_TX_FRAME 0x10
#define MSG_CYC_SET 0x11
#define MSG_FILTER_SET 0x12
#define MSG_CTRL 0x13
#define MSG_CFG_CALIBRATE 0x14
#define MSG_E2E_SET 0x17
#define MSG_HELLO_ACK 0x81
#define MSG_CFG_ACK 0x82
#define MSG_CFG_INFO 0x84
#define MSG_DEVICE_INFO 0x85
#define MSG_CTRL_ACK 0x83
#define MSG_RX_FRAME 0x90
#define MSG_STAT 0x91
#define MSG_TX_ACK 0x92

/* HELLO_ACK feature flags. Bit 0: RX_FRAME.seq is a real packet counter. */
#define HELLO_FLAG_RX_SEQ 0x01
#define HELLO_FLAG_TX_ECHO 0x02
#define HELLO_FLAG_DEVICE_INFO 0x04

/* Packet header flags: request a TX_ACK for this TX_FRAME batch. */
#define HDR_FLAG_ACK_REQ 0x01

/* CFG_SET extension options. */
#define CFG_OPT_ECHO_TX 0x01
#define CFG_OPT_AUTO_STATS 0x02

/* CFG_INFO capability bits (must match core/bstp.py Capability). */
#define CAP_RAW_TIMING (1u << 0)
#define CAP_HW_FILTER (1u << 1)
#define CAP_CLASSIC (1u << 2)
#define CAP_ISO_FD (1u << 3)
#define CAP_NON_ISO_FD (1u << 4)
#define CAP_LISTEN_ONLY (1u << 5)
#define CAP_ECHO_TX (1u << 6)
#define CAP_AUTO_STATS (1u << 7)
#define CAP_CYC_PAUSE (1u << 8)
#define CAP_NO_COMPENSATION (1u << 9)
#define CAP_E2E_PRETX (1u << 10)
#define CAP_TYPED_STATS (1u << 11)
#define CAP_TX_ACK (1u << 12)
#define CAP_CFG_GET (1u << 13)
#define CAP_E2E_MASK (1u << 14)

/* CYC_SET record operations and mode flags. */
#define CYC_OP_SET 0
#define CYC_OP_DELETE 1
#define CYC_OP_PAUSE 2
#define CYC_OP_RESUME 3
#define CYC_FLAG_NO_COMPENSATION 0x01
#define CYC_FLAG_E2E_MASK 0x02

#define MAX_E2E_GROUPS 16
#define MAX_HW_FILTERS 8

/* DEVICE_INFO TLV types and endpoint capability bits (BSTP 0x85). */
#define DEVT_MODEL 1
#define DEVT_HW_VERSION 2
#define DEVT_HW_PROFILE 3
#define DEVT_SERIAL 4
#define DEVT_ENDPOINT 5
#define DEVT_FIRMWARE 6
#define DEVT_POWER_POLICY 7

#if CONFIG_BUSSPY_DEEP_SLEEP
#define POWER_POLICY "auto-sleep"
#else
#define POWER_POLICY "no-sleep"
#endif

#define EP_BUS_CAN 0
#define EP_BUS_ETH 1

#define EP_MODE_CLASSIC (1u << 0)
#define EP_MODE_FD (1u << 1)
#define EP_MODE_ISO (1u << 2)
#define EP_MODE_NON_ISO (1u << 3)
#define EP_MODE_BRS (1u << 4)
#define EP_MODE_LISTEN (1u << 5)
#define EP_MODE_LOOPBACK (1u << 6)

#define EP_FEAT_HW_FILTER (1u << 0)
#define EP_FEAT_TIMESTAMP (1u << 1)
#define EP_FEAT_TX_ACK (1u << 2)
#define EP_FEAT_E2E_PRETX (1u << 3)
#define EP_FEAT_CYC_PAUSE (1u << 4)
#define EP_FEAT_NO_COMP (1u << 5)
#define EP_FEAT_E2E_MASK (1u << 6)

typedef struct {
    uint8_t id;
    uint8_t bus_type;
    bool present;
    uint8_t mode_bits;
    uint32_t max_arb_kbps;
    uint32_t max_data_kbps;
    uint16_t feature_bits;
    const char *label;
} bstp_endpoint_desc_t;

/* Static SKU profile: no board EEPROM/strap is available, so the firmware
 * declares what this build was compiled for instead of faking detection. */
static const bstp_endpoint_desc_t s_endpoints[] = {
    {0, EP_BUS_CAN, true,
     EP_MODE_CLASSIC | EP_MODE_FD | EP_MODE_ISO | EP_MODE_NON_ISO |
         EP_MODE_BRS | EP_MODE_LISTEN | EP_MODE_LOOPBACK,
     1000, 8000,
     EP_FEAT_HW_FILTER | EP_FEAT_TIMESTAMP | EP_FEAT_TX_ACK |
         EP_FEAT_E2E_PRETX | EP_FEAT_CYC_PAUSE | EP_FEAT_NO_COMP |
         EP_FEAT_E2E_MASK,
     "CAN-FD 1"},
    {1, EP_BUS_CAN, false, EP_MODE_CLASSIC, 1000, 0, 0, "CAN 2.0B 1"},
    {2, EP_BUS_ETH, false, 0, 0, 0, 0, "Ethernet"},
    {3, EP_BUS_CAN, MCP2518FD_COUNT > 1,
     EP_MODE_CLASSIC | EP_MODE_FD | EP_MODE_ISO | EP_MODE_NON_ISO |
         EP_MODE_BRS | EP_MODE_LISTEN | EP_MODE_LOOPBACK,
     1000, 8000,
     EP_FEAT_HW_FILTER | EP_FEAT_TIMESTAMP | EP_FEAT_TX_ACK |
         EP_FEAT_E2E_PRETX | EP_FEAT_CYC_PAUSE | EP_FEAT_NO_COMP |
         EP_FEAT_E2E_MASK,
     "CAN-FD 2"},
    {4, EP_BUS_CAN, false, EP_MODE_CLASSIC, 1000, 0, 0, "CAN 2.0B 2"},
    {5, EP_BUS_CAN, false, EP_MODE_CLASSIC, 1000, 0, 0, "CAN 2.0B 3"},
};
#define ENDPOINT_COUNT (sizeof(s_endpoints) / sizeof(s_endpoints[0]))

#define CTRL_BUS_ON 4
#define CTRL_BUS_OFF 5
#define CTRL_RESET 3
#define CTRL_WIFI_ON 8
#define CTRL_WIFI_OFF 9
#define CTRL_WIFI_POWER 11
#define CTRL_DOWNLOAD 12

#define ID_IDE (1u << 31)
#define ID_RTR (1u << 30)
#define ID_ERR (1u << 29)

#define F_FD 0x01
#define F_BRS 0x02
#define F_ESI 0x04
#define F_TX 0x08

typedef struct __attribute__((packed)) {
    uint32_t magic;
    uint8_t version;
    uint8_t msg_type;
    uint16_t seq;
    uint16_t payload_len;
    uint8_t flags;
    uint8_t reserved;
} bstp_header_t;

typedef struct __attribute__((packed)) {
    uint64_t ts_us;
    uint32_t raw_id;
    uint8_t chn;
    uint8_t len;
    uint8_t flags;
    uint8_t reserved;
} bstp_frame_hdr_t;

typedef struct __attribute__((packed)) {
    uint8_t channel;
    uint8_t tdc_mode;
    int8_t tdc_offset;
    uint8_t sample_point;
    uint32_t arb_kbps;
    uint32_t data_kbps;
    uint8_t flags;
    uint8_t reserved[3];
} bstp_cfg_t;

typedef struct __attribute__((packed)) {
    uint8_t status;
    uint8_t tdc_mode;
    int8_t tdc_offset;
    uint8_t sample_point;
    uint32_t arb_kbps;
    uint32_t data_kbps;
    int8_t recommended;
    uint8_t reserved[3];
} bstp_cfg_ack_t;

typedef struct __attribute__((packed)) {
    uint8_t ctrl_type;      /* 0 classic, 1 ISO FD, 2 non-ISO FD */
    uint8_t ctrl_mode;      /* 0 normal, 1 listen-only, 2 loopback */
    uint8_t timing_mode;    /* 0 baudrate, 1 raw NBTCFG/DBTCFG */
    uint8_t opt_flags;      /* CFG_OPT_* */
    uint32_t arb_nbcfg;
    uint32_t data_nbcfg;
    uint32_t reserved;
} bstp_cfg_ext_t;

typedef struct __attribute__((packed)) {
    uint8_t ctrl_type;
    uint8_t ctrl_mode;
    uint8_t filter_count;
    uint8_t opt_flags;
    uint32_t arb_nbcfg;
    uint32_t data_nbcfg;
    uint8_t reserved[4];
} bstp_cfg_ack_ext_t;

typedef struct __attribute__((packed)) {
    uint8_t profile;         /* 1 or 11 (0 = legacy G is host-side) */
    uint8_t counter_mod;
    uint8_t byte_offset;
    uint8_t data_length_bytes;
    uint16_t data_id;
    uint16_t counter_offset_bits;
    uint8_t crc_offset_bits;
    uint8_t data_id_mode;
    uint8_t counter_bits;
    uint8_t reserved;
    uint32_t counter_init;
} bstp_e2e_entry_t;

typedef struct {
    bool used;
    uint8_t profile;
    uint8_t counter_mod;
    uint8_t byte_offset;
    uint8_t data_length_bytes;
    uint16_t data_id;
    uint16_t counter_offset_bits;
    uint8_t crc_offset_bits;
    uint8_t data_id_mode;
    uint8_t counter_bits;
    uint32_t counter;
} e2e_group_t;

static const char *TAG = "bstp";
/* Only transport writes are global. CAN transactions and cyclic tables have
 * independent per-controller mutexes; never hold a spinlock across SPI/IO. */
static SemaphoreHandle_t s_tx_lock;
static portMUX_TYPE s_state_mux = portMUX_INITIALIZER_UNLOCKED;
#define BUS_PROBE_ID 0x7F0u
#define BUS_PROBE_PERIOD_MS 2000
#define BUS_PROBE_QUEUE_WAIT_US 500
#define BUS_PROBE_DRAIN_WAIT_US 8000
#define BUS_PROBE_FAIL_LIMIT 3
#define BUS_PROBE_RECOVER_LIMIT 8
#define CAN_SEND_WAIT pdMS_TO_TICKS(3)
#define CAN_CONTROL_WAIT pdMS_TO_TICKS(20)
static uint8_t s_rx_buf[BSTP_BUF_SIZE];
static size_t s_rx_len;
static bool s_usb_rx_gap;              /* s_state_mux: stream lost bytes */
static uint32_t s_usb_rx_dropped;      /* s_state_mux: bytes lost to full buffer */
static uint16_t s_rx_seq;              /* protected by the transport mutex */
static TickType_t s_last_host_tick;    /* protected by s_state_mux */
static uint32_t s_proto_reject;        /* packets refused before dispatch */

#define JITTER_SAMPLES 256
#define MAX_CYC_SLOTS 128             /* per endpoint */
#define CYC_SLOT_GROW_STEP 8
/* Frames queued but not yet proven to have left the bus. The controller only
 * proves that by reporting an empty queue, so the record has to hold every
 * frame queued since the last empty observation. Kept below MCP_TXQ_DEPTH so
 * the bus probe still finds a free object. */
#define CYC_INFLIGHT_MAX 6
#define CYC_RX_BURST_GAP_US 500
/* Upper bound for yielding to the RX FIFO half-full back-pressure; a stuck RX
 * path must not hold the cyclic pass forever. */
#define CYC_RX_HALF_WAIT_US 5000
#define CYC_RX_GUARD_US 250
#define RX_QUEUE_BYTES ((size_t)CONFIG_BUSSPY_HOST_CACHE_KB * 1024u)
#define TX_ECHO_QUEUE_BYTES (RX_QUEUE_BYTES / 4u)
#define RX_DRAIN_BATCH 32
#define RX_ECHO_GUARD_DEPTH RX_DRAIN_BATCH
#define RX_POLL_BATCH 4
#define CYC_RUN_BUDGET_US 1000
/* Runaway guard only: a pass normally sends every due slot, but a full table
 * that all came due at once must not hold the channel for tens of
 * milliseconds. */
#define CYC_PASS_CAP_US 4000
/* The controller error state is sampled at most this often: a pass runs per
 * deadline, and an SPI register read on every one of them would cost more than
 * the frames it protects. */
#define CYC_CTRL_CHECK_US 20000
/* Longest the cyclic path waits for a busy TXQ before deferring the frame to
 * the next pass. Covers a 64-byte FD frame at 500k/2M; the wait returns as
 * soon as the queue drains, so a longer cap only matters when TX is stuck. */
#define CYC_TXQ_WAIT_US 500
/* An over-budget pass must let the lower-priority RX tasks run, but a whole
 * vTaskDelay tick (1 ms at 1 kHz tick rate) costs more than the pass itself
 * and caps throughput at one pass per millisecond. */
#define CYC_YIELD_US 100
typedef struct {
    mcp2518fd_frame_t frame;
    bool tx;
} rx_queue_entry_t;

typedef struct {
    portMUX_TYPE mux;
    SemaphoreHandle_t producer_lock;
    rx_queue_entry_t *entries;
    volatile uint32_t head;
    volatile uint32_t tail;
    uint32_t generation;
    uint32_t capacity;
} rx_queue_t;
typedef struct {
    bool used;
    bool no_comp;
    bool e2e_mask;
    bool paused;
    bool precise;
    uint8_t channel;
    bool defer_counted;    /* this due occurrence already counted as deferred */
    uint16_t slot_id;
    uint16_t e2e_idx;
    uint32_t period_us;
    int64_t next_due_mcp_us;
    int64_t pause_phase_us;
    uint32_t miss;
    mcp2518fd_frame_t frame;
} cyc_slot_t;

typedef struct {
    uint32_t rx_frames;
    uint32_t tx_frames;
    uint32_t tx_fail;
    uint32_t cyc_miss;
    uint32_t cyc_drop;      /* cyclic frames lost at the TXQ */
    uint32_t cyc_defer;     /* cyclic frames postponed to a later pass */
    uint32_t cyc_pass_count; /* passes that had at least one due slot */
    uint32_t cyc_sleep_count; /* passes that ended with the budget sleep */
    uint32_t cyc_work_us;   /* time spent scanning and sending inside passes */
    uint32_t cyc_wait_us;   /* time spent waiting for a free TXQ slot */
    uint32_t cyc_send_us;   /* time spent queueing frames on the controller */
    uint32_t cyc_scan_us;   /* time spent collecting the due slots */
    uint32_t cyc_commit_us; /* time spent committing deadlines/E2E per slot */
    uint32_t cyc_lock_us;   /* time spent waiting for the channel CAN mutex */
    uint32_t cyc_echo_us;   /* time spent echoing cyclic frame batches */
    uint32_t cyc_late_max_us; /* worst deadline-to-pass-start lateness */
    uint32_t cyc_lock_max_us; /* worst single wait for the channel CAN mutex */
    uint32_t cyc_wait_max_us; /* worst single wait for a free TXQ slot */
    uint32_t cyc_commit_max_us; /* worst single deadline/E2E commit */
    uint32_t cyc_send_max_us; /* worst single frame queueing time */
    uint32_t cyc_echo_max_us; /* worst cyclic TX echo batch enqueue */
    uint32_t tx_echo_count;
    uint32_t tx_echo_drop;
    uint32_t rx_queue_drop;
    uint32_t cyc_reject;     /* slot table full or malformed cyclic record */
    uint32_t cyc_e2e_skip;   /* configured E2E groups skipped at runtime */
    uint32_t cyc_suspend_count; /* passes skipped because the bus cannot ACK */
    uint32_t cyc_suspend_us; /* time spent with cyclic sending suspended */
    uint32_t cyc_suspend_bus_count;
    uint32_t cyc_suspend_ctrl_count;
    uint32_t peak_load_permille;
    uint32_t bus_probe_fail;
    uint32_t bus_probe_ok;
    uint32_t bus_probe_bad;
    uint32_t bus_probe_skip;
    uint32_t bus_probe_timeout;
    uint32_t bus_probe_last_err;
    bool bus_probe_seen;
    bool bus_fault;
    uint32_t jitter_us[JITTER_SAMPLES];
    uint32_t jitter_count;
    uint32_t jitter_index;
    uint64_t bus_busy_us;
    int64_t load_last_us;
} channel_stats_t;

typedef struct {
    const uint8_t channel;
    const unsigned physical_index;
    SemaphoreHandle_t can_lock;
    SemaphoreHandle_t cyc_lock;
    volatile int64_t cyc_due_esp;     /* next cyclic deadline, 0 when idle */
    volatile uint32_t cyc_armed_esp32; /* timer ISR: wrap-safe deadline */
    volatile uint32_t cyc_isr_late_max_us; /* timer ISR: worst wake lateness */
    volatile bool cyc_measure_isr;    /* timer ISR: measure this deadline */
    TaskHandle_t cyc_task;            /* set by cyc_task, read by the timer */
    uint8_t cyc_rr;                   /* rotating start inside the due set */
    int64_t cyc_rx_last_send_us;
    bool ctrl_fault;                  /* s_state_mux: controller error state */
    bool cyc_suspended;               /* s_state_mux: cyclic sending stopped */
    int64_t cyc_suspend_since_us;     /* s_state_mux: 0 when not suspended */
    int64_t cyc_ctrl_check_us;        /* cyc_task only: last TREC sample */
    /* Frames queued since the controller last reported an empty queue. An
     * empty queue is the only proof that everything queued left the bus, so
     * every frame queued after it has to stay on record until the next one.
     * cyc_lock. */
    struct {
        bool has_jitter;
        uint32_t jitter_us;
        mcp2518fd_frame_t frame;
    } inflight[CYC_INFLIGHT_MAX];
    uint8_t inflight_head;             /* cyc_lock: oldest recorded frame */
    uint8_t inflight_count;            /* cyc_lock */
    uint8_t opt_flags;                  /* s_state_mux */
    channel_stats_t stats;              /* s_state_mux */
    e2e_group_t e2e[MAX_E2E_GROUPS];      /* cyc_lock */
    cyc_slot_t *cyc;                     /* cyc_lock: grown on demand */
    uint8_t cyc_capacity;                /* cyc_lock: allocated slots */
    uint8_t cyc_count;                   /* cyc_lock: used slots */
    uint32_t cyc_generation;             /* cyc_lock: slot table mutations */
    uint8_t cyc_scan_limit;              /* cyc_lock: highest used slot + 1 */
    mcp_filter_t hw_filters[MAX_HW_FILTERS]; /* can_lock */
    uint8_t hw_filter_count;
} channel_ctx_t;

static void note_proto_reject(const char *reason, uint16_t length);
static void note_cyc_reject(channel_ctx_t *ctx, const char *reason);
static uint32_t sat_add_u32(uint32_t base, uint32_t add);

static channel_ctx_t s_channels[] = {
    {.channel = 0, .physical_index = 0,
     .opt_flags = CFG_OPT_ECHO_TX | CFG_OPT_AUTO_STATS},
#if MCP2518FD_COUNT > 1
    {.channel = 3, .physical_index = 1,
     .opt_flags = CFG_OPT_ECHO_TX | CFG_OPT_AUTO_STATS},
#endif
};
#define CAN_CHANNEL_COUNT (sizeof(s_channels) / sizeof(s_channels[0]))
_Static_assert(MCP2518FD_COUNT == CAN_CHANNEL_COUNT,
               "BSTP channels must match the hardware profile");
static rx_queue_t s_rx_queues[CAN_CHANNEL_COUNT] = {
    { .mux = portMUX_INITIALIZER_UNLOCKED },
#if MCP2518FD_COUNT > 1
    { .mux = portMUX_INITIALIZER_UNLOCKED },
#endif
};
static rx_queue_t s_tx_echo_queues[CAN_CHANNEL_COUNT] = {
    { .mux = portMUX_INITIALIZER_UNLOCKED },
#if MCP2518FD_COUNT > 1
    { .mux = portMUX_INITIALIZER_UNLOCKED },
#endif
};

/* Endpoint IDs are not physical indices. Unknown IDs must never fall back to
 * CAN1, including queries and malformed requests. */
static channel_ctx_t *channel_context(uint8_t channel)
{
    switch (channel) {
    case 0: return &s_channels[0];
#if MCP2518FD_COUNT > 1
    case 3: return &s_channels[1];
#endif
    default: return NULL;
    }
}

static mcp2518fd_t *channel_device(const channel_ctx_t *ctx)
{
    return ctx != NULL ? mcp2518fd_get(ctx->physical_index) : NULL;
}

/* The 64-bit cyclic deadline is read by the cyclic task and the RX task on a
 * 32-bit core: split loads/stores can tear, so it goes through the state
 * spinlock. The wake timer ISR does not read this value. */
static inline __attribute__((always_inline)) int64_t
cyc_due_load(const channel_ctx_t *ctx)
{
    portENTER_CRITICAL(&s_state_mux);
    const int64_t value = ctx->cyc_due_esp;
    portEXIT_CRITICAL(&s_state_mux);
    return value;
}

static inline __attribute__((always_inline)) void
cyc_due_store(channel_ctx_t *ctx, int64_t value)
{
    portENTER_CRITICAL(&s_state_mux);
    ctx->cyc_due_esp = value;
    portEXIT_CRITICAL(&s_state_mux);
}

static bool channel_ready(const channel_ctx_t *ctx)
{
    mcp2518fd_t *dev = channel_device(ctx);
    return dev != NULL && mcp2518fd_is_ready(dev);
}

static bool channel_can_transmit(const channel_ctx_t *ctx)
{
    return mcp2518fd_can_transmit(channel_device(ctx));
}

static uint8_t channel_options(channel_ctx_t *ctx)
{
    portENTER_CRITICAL(&s_state_mux);
    const uint8_t flags = ctx->opt_flags;
    portEXIT_CRITICAL(&s_state_mux);
    return flags;
}

static int64_t timebase_now_mcp(void)
{
    if (!clock_sync_channel_valid(0)) {
        return 0;
    }
    const int64_t now = clock_sync_esp_to_mcp(esp_timer_get_time());
    return now > 0 ? now : 0;
}

static int64_t timebase_mcp_to_esp(int64_t mcp_us)
{
    return mcp_us > 0 && clock_sync_channel_valid(0)
               ? clock_sync_mcp_to_esp((uint64_t)mcp_us) : 0;
}

static StreamBufferHandle_t s_usb_stream;

_Static_assert(sizeof(bstp_header_t) == 12, "BSTP header must be 12 bytes");
_Static_assert(sizeof(bstp_frame_hdr_t) == 16, "BSTP frame header must be 16 bytes");
_Static_assert(sizeof(bstp_cfg_t) == 16, "BSTP config must be 16 bytes");
_Static_assert(sizeof(bstp_cfg_ack_t) == 16, "BSTP ack must be 16 bytes");
_Static_assert(sizeof(bstp_cfg_ext_t) == 16, "BSTP cfg ext must be 16 bytes");
_Static_assert(sizeof(bstp_cfg_ack_ext_t) == 16, "BSTP ack ext must be 16 bytes");
_Static_assert(sizeof(bstp_e2e_entry_t) == 16, "BSTP E2E entry must be 16 bytes");

static void put_u32(uint8_t *p, uint32_t value)
{
    p[0] = (uint8_t)value;
    p[1] = (uint8_t)(value >> 8);
    p[2] = (uint8_t)(value >> 16);
    p[3] = (uint8_t)(value >> 24);
}

static uint32_t get_u32(const uint8_t *p)
{
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static void put_u64(uint8_t *p, uint64_t value)
{
    put_u32(p, (uint32_t)value);
    put_u32(p + 4, (uint32_t)(value >> 32));
}

/* Sort only the private snapshot, never while holding a spinlock. */
static uint32_t jitter_p99(channel_stats_t *stats)
{
    const uint32_t count = stats->jitter_count;
    if (count == 0) {
        return 0;
    }
    uint32_t *copy = stats->jitter_us;
    for (uint32_t i = 1; i < count; i++) {
        const uint32_t value = copy[i];
        uint32_t j = i;
        while (j > 0 && copy[j - 1] > value) {
            copy[j] = copy[j - 1];
            j--;
        }
        copy[j] = value;
    }
    return copy[(count * 99u) / 100u];
}

/* Rough bus-time estimate; exact stuffing/CRC bits are not modelled. */
static uint32_t frame_bus_time(const mcp2518fd_frame_t *frame)
{
    if (frame == NULL) {
        return 0;
    }
    const uint32_t overhead = frame->extended ? 67u : 47u;
    return frame->fd ? overhead * 2u + (uint32_t)frame->dlc * 4u
                    : (overhead + (uint32_t)frame->dlc * 8u) * 2u;
}

static esp_err_t send_packet(uint8_t msg_type, uint16_t seq,
                             const uint8_t *payload, uint16_t length)
{
    if (s_tx_lock == NULL) {
        return ESP_ERR_INVALID_STATE;
    }
    if (length > BSTP_MAX_PAYLOAD) {
        return ESP_ERR_INVALID_SIZE;
    }
    bstp_header_t header = {
        .magic = BSTP_MAGIC,
        .version = BSTP_VERSION,
        .msg_type = msg_type,
        .seq = seq,
        .payload_len = length,
        .flags = 0,
        .reserved = 0,
    };
    xSemaphoreTake(s_tx_lock, portMAX_DELAY);
    if (msg_type == MSG_RX_FRAME) {
        header.seq = s_rx_seq;
    }
    esp_err_t err;
    if (usb_link_connected()) {
        uint8_t frame[sizeof(header) + BSTP_MAX_PAYLOAD];
        memcpy(frame, &header, sizeof(header));
        if (length != 0 && payload != NULL) {
            memcpy(frame + sizeof(header), payload, length);
        }
        err = usb_link_write(frame, sizeof(header) + length);
        /* Reserve the next available FIFO space for control replies. */
        for (int attempt = 0;
             attempt < 20 && err == ESP_ERR_NO_MEM &&
             msg_type != MSG_RX_FRAME && msg_type != MSG_TX_FRAME &&
             usb_link_connected(); attempt++) {
            vTaskDelay(1);
            err = usb_link_write(frame, sizeof(header) + length);
        }
    } else {
        const int header_bytes = uart_write_bytes(BSTP_UART, &header, sizeof(header));
        const int payload_bytes = length == 0 || payload == NULL ? 0 :
            uart_write_bytes(BSTP_UART, payload, length);
        err = header_bytes == sizeof(header) &&
              payload_bytes == (length == 0 || payload == NULL ? 0 : length)
            ? ESP_OK : ESP_FAIL;
    }
    if (err == ESP_OK && msg_type == MSG_RX_FRAME) {
        s_rx_seq++;
    }
    xSemaphoreGive(s_tx_lock);
    return err;
}

/* Caller owns this channel's CAN mutex. No global CAN serialization. */
static esp_err_t can_send(channel_ctx_t *ctx, mcp2518fd_frame_t *frame)
{
    if (!channel_can_transmit(ctx)) {
        return ESP_ERR_INVALID_STATE;
    }
    mcp2518fd_t *dev = channel_device(ctx);
    const uint32_t master_generation = clock_sync_master_generation();
    const esp_err_t err = mcp2518fd_read_timestamp(
        dev, &frame->timestamp_us, &frame->timestamp_generation);
    if (err != ESP_OK) return err;
    frame->timestamp_us = clock_sync_local_to_master(
        ctx->physical_index, frame->timestamp_us, frame->timestamp_generation);
    frame->timestamp_generation = master_generation;
    return mcp2518fd_send(dev, frame, CAN_SEND_WAIT);
}

static esp_err_t can_send_cyclic(channel_ctx_t *ctx, mcp2518fd_frame_t *frame,
                                 int64_t due_mcp_us, uint32_t txq_address)
{
    if (!channel_can_transmit(ctx)) {
        return ESP_ERR_INVALID_STATE;
    }
    frame->timestamp_us = due_mcp_us;
    frame->timestamp_generation = clock_sync_master_generation();
    return mcp2518fd_send_queued_at(channel_device(ctx), frame, txq_address);
}

static esp_err_t can_send_locked(channel_ctx_t *ctx,
                                 mcp2518fd_frame_t *frame)
{
    if (ctx == NULL) {
        return ESP_ERR_INVALID_ARG;
    }
    if (ctx->can_lock == NULL ||
        xSemaphoreTake(ctx->can_lock, CAN_SEND_WAIT) != pdTRUE) {
        bstp_link_note_tx(ctx->channel, false, frame);
        return ESP_ERR_TIMEOUT;
    }
    const esp_err_t err = can_send(ctx, frame);
    bstp_link_note_tx(ctx->channel, err == ESP_OK, frame);
    xSemaphoreGive(ctx->can_lock);
    return err;
}

bool bstp_link_bus_fault(uint8_t channel)
{
    channel_ctx_t *ctx = channel_context(channel);
    portENTER_CRITICAL(&s_state_mux);
    const bool fault = ctx != NULL && ctx->stats.bus_fault;
    portEXIT_CRITICAL(&s_state_mux);
    return fault;
}

bool bstp_link_bus_ack_confirmed(uint8_t channel)
{
    channel_ctx_t *ctx = channel_context(channel);
    portENTER_CRITICAL(&s_state_mux);
    const bool confirmed = ctx != NULL && ctx->stats.bus_probe_seen &&
                           ctx->stats.bus_probe_fail == 0 &&
                           !ctx->stats.bus_fault;
    portEXIT_CRITICAL(&s_state_mux);
    return confirmed;
}

void bstp_link_note_tx(uint8_t channel, bool ok,
                        const mcp2518fd_frame_t *frame)
{
    channel_ctx_t *ctx = channel_context(channel);
    if (ctx == NULL) {
        return;
    }
    const uint32_t busy_us = ok ? frame_bus_time(frame) : 0;
    portENTER_CRITICAL(&s_state_mux);
    if (ok) {
        ctx->stats.tx_frames++;
        ctx->stats.bus_busy_us += busy_us;
    } else {
        ctx->stats.tx_fail++;
    }
    portEXIT_CRITICAL(&s_state_mux);
    if (ok) {
        rgb_status_note_tx();
    }
}

void bstp_link_get_counters(uint8_t channel, uint32_t *rx, uint32_t *tx,
                            uint32_t *fail)
{
    channel_ctx_t *ctx = channel_context(channel);
    portENTER_CRITICAL(&s_state_mux);
    if (rx) *rx = ctx != NULL ? ctx->stats.rx_frames : 0;
    if (tx) *tx = ctx != NULL ? ctx->stats.tx_frames : 0;
    if (fail) *fail = ctx != NULL ? ctx->stats.tx_fail : 0;
    portEXIT_CRITICAL(&s_state_mux);
}

bool bstp_link_host_connected(void)
{
    portENTER_CRITICAL(&s_state_mux);
    const TickType_t last = s_last_host_tick;
    portEXIT_CRITICAL(&s_state_mux);
    return last != 0 && (xTaskGetTickCount() - last) < pdMS_TO_TICKS(3000);
}

static bool usb_rx_gap_take(uint32_t *dropped)
{
    bool gap = false;
    portENTER_CRITICAL(&s_state_mux);
    if (s_usb_rx_gap) {
        s_usb_rx_gap = false;
        gap = true;
        if (dropped != NULL) {
            *dropped = s_usb_rx_dropped;
        }
    }
    portEXIT_CRITICAL(&s_state_mux);
    return gap;
}

static void usb_rx_gap_report(uint32_t dropped, uint32_t *last_logged)
{
    if (*last_logged == 0 || dropped - *last_logged >= 256u) {
        ESP_LOGW(TAG, "USB RX stream full, dropped bytes (%lu total)",
                 (unsigned long)dropped);
        *last_logged = dropped;
    }
}

void bstp_link_usb_rx(const uint8_t *data, size_t length)
{
    if (s_usb_stream != NULL && data != NULL && length > 0) {
        const size_t sent = xStreamBufferSend(s_usb_stream, data, length, 0);
        if (sent < length) {
            portENTER_CRITICAL(&s_state_mux);
            s_usb_rx_dropped = sat_add_u32(s_usb_rx_dropped,
                                           (uint32_t)(length - sent));
            s_usb_rx_gap = true;
            portEXIT_CRITICAL(&s_state_mux);
        }
    }
}

static uint16_t encode_rx_frames(const rx_queue_entry_t *entries, size_t count,
                                 uint8_t channel, uint8_t *payload,
                                 uint64_t *busy_us, size_t *encoded,
                                 size_t *consumed)
{
    uint16_t used = 0;
    const size_t max_payload = usb_link_connected() &&
        CONFIG_TINYUSB_CDC_TX_BUFSIZE < BSTP_MAX_PAYLOAD + sizeof(bstp_header_t)
            ? CONFIG_TINYUSB_CDC_TX_BUFSIZE - sizeof(bstp_header_t)
            : BSTP_MAX_PAYLOAD;
    *busy_us = 0;
    *encoded = 0;
    *consumed = 0;
    for (size_t i = 0; i < count; i++) {
        const mcp2518fd_frame_t *frame = &entries[i].frame;
        if (frame->dlc > 64) {
            (*consumed)++;
            continue;
        }
        const uint16_t padded = (uint16_t)((frame->dlc + 3u) & ~3u);
        const uint16_t record_len = (uint16_t)(16 + padded);
        if (used + record_len > max_payload) {
            break;
        }
        bstp_frame_hdr_t *header = (bstp_frame_hdr_t *)(payload + used);
        /* RX timestamps are already translated by main; TX is translated
         * before enqueueing. */
        header->ts_us = frame->timestamp_us;
        header->raw_id = frame->id & 0x1FFFFFFF;
        if (frame->extended) header->raw_id |= ID_IDE;
        if (frame->rtr) header->raw_id |= ID_RTR;
        header->chn = channel;
        header->len = frame->dlc;
        header->flags = (entries[i].tx ? F_TX : 0) |
                        (frame->fd ? F_FD : 0) |
                        (frame->brs ? F_BRS : 0) |
                        (frame->esi ? F_ESI : 0);
        header->reserved = 0;
        memcpy(payload + used + 16, frame->data, frame->dlc);
        memset(payload + used + 16 + frame->dlc, 0, padded - frame->dlc);
        used += record_len;
        (*encoded)++;
        (*consumed)++;
        if (!entries[i].tx) {
            *busy_us += frame_bus_time(frame);
        }
    }
    return used;
}

static void enqueue_host_frames(channel_ctx_t *ctx,
                                const mcp2518fd_frame_t *frames, size_t count,
                                bool tx)
{
    if (frames == NULL || count == 0) {
        return;
    }
    const unsigned queue_index = ctx->physical_index;
    rx_queue_t *queue = tx ? &s_tx_echo_queues[queue_index]
                           : &s_rx_queues[queue_index];
    if (queue->producer_lock == NULL) {
        return;
    }
    size_t valid = 0;
    for (size_t i = 0; i < count; i++) {
        if (frames[i].dlc <= 64) {
            valid++;
        }
    }
    if (valid == 0) {
        return;
    }
    const size_t excess = valid > queue->capacity ? valid - queue->capacity : 0;
    const size_t keep = valid - excess;
    /* The queue lives in PSRAM, so the frame copies must happen with interrupts
     * enabled. Producers serialize here; the spinlock only reserves ring slots
     * and publishes the new head. */
    xSemaphoreTake(queue->producer_lock, portMAX_DELAY);
    uint32_t dropped = (uint32_t)excess;
    uint32_t base_head = 0;
    uint32_t generation = 0;
    portENTER_CRITICAL(&queue->mux);
    base_head = queue->head;
    generation = queue->generation;
    uint32_t cursor = base_head;
    uint32_t tail = queue->tail;
    for (size_t i = 0; i < keep; i++) {
        if (cursor - tail >= queue->capacity) {
            tail++;
            dropped++;
        }
        cursor++;
    }
    queue->tail = tail;
    portEXIT_CRITICAL(&queue->mux);

    /* Slots [base_head, base_head + keep) are outside [tail, base_head), which
     * is the only range the consumer may read until the head is published. */
    uint64_t busy_us = 0;
    size_t skipped = 0;
    size_t written = 0;
    for (size_t i = 0; i < count && written < keep; i++) {
        if (frames[i].dlc > 64) {
            continue;
        }
        if (skipped < excess) {
            skipped++;
            continue;
        }
        rx_queue_entry_t *entry =
            &queue->entries[(base_head + written) % queue->capacity];
        entry->frame = frames[i];
        entry->tx = tx;
        if (!tx) {
            busy_us += frame_bus_time(&frames[i]);
        }
        written++;
    }

    bool committed = false;
    portENTER_CRITICAL(&queue->mux);
    if (queue->generation == generation) {
        queue->head = base_head + (uint32_t)written;
        committed = true;
    }
    portEXIT_CRITICAL(&queue->mux);

    if (committed) {
        portENTER_CRITICAL(&s_state_mux);
        if (tx) {
            ctx->stats.tx_echo_count += (uint32_t)written;
            ctx->stats.tx_echo_drop += dropped;
        } else {
            ctx->stats.rx_frames += (uint32_t)written;
            ctx->stats.rx_queue_drop += dropped;
            ctx->stats.bus_busy_us += busy_us;
        }
        portEXIT_CRITICAL(&s_state_mux);
    } else {
        portENTER_CRITICAL(&s_state_mux);
        if (tx) {
            ctx->stats.tx_echo_drop += (uint32_t)written;
        } else {
            ctx->stats.rx_queue_drop += (uint32_t)written;
        }
        portEXIT_CRITICAL(&s_state_mux);
    }
    xSemaphoreGive(queue->producer_lock);
}

void bstp_link_send_rx_batch(const mcp2518fd_frame_t *frames, size_t count,
                             uint8_t channel)
{
    channel_ctx_t *ctx = channel_context(channel);
    if (frames == NULL || count == 0 || !channel_ready(ctx)) {
        return;
    }
    enqueue_host_frames(ctx, frames, count, false);
}

void bstp_link_send_rx(const mcp2518fd_frame_t *frame, uint8_t channel,
                       uint64_t ts_us)
{
    if (frame == NULL) {
        return;
    }
    mcp2518fd_frame_t copy = *frame;
    copy.timestamp_us = ts_us;
    bstp_link_send_rx_batch(&copy, 1, channel);
}

static size_t drain_host_queue(rx_queue_t *queue, uint8_t channel)
{
    uint8_t payload[BSTP_MAX_PAYLOAD];
    rx_queue_entry_t batch[RX_DRAIN_BATCH];
    uint32_t tail = 0;
    uint32_t head = 0;
    uint32_t generation = 0;
    size_t count = 0;
    portENTER_CRITICAL(&queue->mux);
    tail = queue->tail;
    head = queue->head;
    generation = queue->generation;
    count = head - tail;
    if (count > RX_DRAIN_BATCH) count = RX_DRAIN_BATCH;
    for (size_t n = 0; n < count; n++) {
        batch[n] = queue->entries[(tail + n) % queue->capacity];
    }
    portEXIT_CRITICAL(&queue->mux);
    if (count == 0) {
        return 0;
    }
    uint64_t busy_us = 0;
    size_t encoded = 0;
    size_t consumed = 0;
    const uint16_t used = encode_rx_frames(
        batch, count, channel, payload, &busy_us, &encoded, &consumed);
    if (used == 0 || encoded == 0 ||
        send_packet(MSG_RX_FRAME, 0, payload, used) != ESP_OK) {
        if (used == 0 || encoded == 0) {
            /* Only skipped records (dlc > 64): retire them so the queue can
             * reach the records behind them instead of resending nothing. */
            portENTER_CRITICAL(&queue->mux);
            if (queue->generation == generation &&
                (uint32_t)(queue->tail - tail) < (uint32_t)consumed) {
                queue->tail = tail + (uint32_t)consumed;
            }
            portEXIT_CRITICAL(&queue->mux);
        }
        return 0;
    }
    portENTER_CRITICAL(&queue->mux);
    if (queue->generation == generation &&
        (uint32_t)(queue->tail - tail) < (uint32_t)consumed) {
        queue->tail = tail + (uint32_t)consumed;
    }
    portEXIT_CRITICAL(&queue->mux);
    return encoded;
}

static uint32_t host_queue_depth(rx_queue_t *queue)
{
    portENTER_CRITICAL(&queue->mux);
    const uint32_t depth = queue->head - queue->tail;
    portEXIT_CRITICAL(&queue->mux);
    return depth;
}

static void rx_drain_task(void *arg)
{
    (void)arg;
    size_t first = 0;
    const size_t queue_count = CAN_CHANNEL_COUNT;
    while (true) {
        if (bstp_link_host_connected()) {
            uint32_t rx_depth = 0;
            for (size_t n = 0; n < queue_count; n++) {
                const size_t index = (first + n) % queue_count;
                (void)drain_host_queue(&s_rx_queues[index],
                                       s_channels[index].channel);
                rx_depth += host_queue_depth(&s_rx_queues[index]);
            }
            if (rx_depth < RX_ECHO_GUARD_DEPTH) {
                for (size_t n = 0; n < queue_count; n++) {
                    const size_t index = (first + n) % queue_count;
                    (void)drain_host_queue(&s_tx_echo_queues[index],
                                           s_channels[index].channel);
                }
            }
            first = (first + 1) % queue_count;
        }
        vTaskDelay(1);
    }
}

void bstp_link_send_tx_batch(const mcp2518fd_frame_t *frames, size_t count,
                             uint8_t channel)
{
    channel_ctx_t *ctx = channel_context(channel);
    if (frames == NULL || count == 0 || ctx == NULL ||
        (channel_options(ctx) & CFG_OPT_ECHO_TX) == 0 ||
        !channel_ready(ctx) || !bstp_link_host_connected()) {
        return;
    }
    if (count > CYC_INFLIGHT_MAX) {
        count = CYC_INFLIGHT_MAX;
    }
    mcp2518fd_frame_t copies[CYC_INFLIGHT_MAX];
    size_t valid = 0;
    for (size_t i = 0; i < count; i++) {
        if (frames[i].dlc > 64) {
            continue;
        }
        copies[valid] = frames[i];
        copies[valid].timestamp_us = clock_sync_local_to_master(
            0, frames[i].timestamp_us, frames[i].timestamp_generation);
        valid++;
    }
    enqueue_host_frames(ctx, copies, valid, true);
}

void bstp_link_send_tx(const mcp2518fd_frame_t *frame, uint8_t channel)
{
    bstp_link_send_tx_batch(frame, 1, channel);
}

static void handle_tx_frames(const uint8_t *payload, uint16_t length,
                             uint16_t seq, bool ack_req)
{
    uint16_t offset = 0;
    uint8_t ok_count = 0;
    uint8_t fail_count = 0;
    uint32_t first_error = 0xFFFFFFFFu;
    uint16_t frame_index = 0;
    while (offset + sizeof(bstp_frame_hdr_t) <= length) {
        bstp_frame_hdr_t header;
        memcpy(&header, payload + offset, sizeof(header));
        offset += sizeof(header);
        const uint16_t padded = (uint16_t)((header.len + 3u) & ~3u);
        if (header.len > 64 || offset + padded > length) {
            break;
        }
        for (uint16_t i = header.len; i < padded; i++) {
            if (payload[offset + i] != 0) {
                return;                 /* malformed padding: drop whole packet */
            }
        }

        channel_ctx_t *ctx = channel_context(header.chn);
        if (ctx == NULL) {
            /* Reject absent/unknown endpoints without touching either CAN. */
            if (fail_count < 255) {
                fail_count++;
            }
            if (first_error == 0xFFFFFFFFu) {
                first_error = frame_index;
            }
            frame_index++;
            offset += padded;
            continue;
        }

        mcp2518fd_frame_t frame = {
            .id = header.raw_id & 0x1FFFFFFF,
            .dlc = header.len,
            .extended = (header.raw_id & ID_IDE) != 0,
            .fd = (header.flags & F_FD) != 0,
            .brs = (header.flags & F_BRS) != 0,
            .esi = (header.flags & F_ESI) != 0,
            .rtr = (header.raw_id & ID_RTR) != 0,
        };
        memcpy(frame.data, payload + offset, header.len);
        const esp_err_t err = can_send_locked(ctx, &frame);
        if (err == ESP_OK) {
            ok_count++;
            bstp_link_send_tx(&frame, (uint8_t)header.chn);
        } else {
            if (fail_count < 255) {
                fail_count++;
            }
            if (first_error == 0xFFFFFFFFu) {
                first_error = frame_index;
            }
            ESP_LOGW(TAG, "host TX failed: %s", esp_err_to_name(err));
        }
        frame_index++;
        offset += padded;
    }
    if (ack_req) {
        uint8_t ack[12] = {0};
        ack[0] = ok_count;
        ack[1] = fail_count;
        put_u32(ack + 4, first_error);
        put_u32(ack + 8, fail_count == 0 ? 0u : (ok_count == 0 ? 2u : 1u));
        send_packet(MSG_TX_ACK, seq, ack, sizeof(ack));
    }
}

static void send_cfg_ack(uint16_t seq, uint8_t status,
                         const bstp_cfg_t *cfg, int8_t recommended)
{
    bstp_cfg_ack_t ack = {
        .status = status,
        .tdc_mode = cfg ? cfg->tdc_mode : 0,
        .tdc_offset = cfg ? cfg->tdc_offset : 0,
        .sample_point = cfg ? cfg->sample_point : 80,
        .arb_kbps = cfg ? cfg->arb_kbps : 500,
        .data_kbps = cfg ? cfg->data_kbps : 2000,
        .recommended = recommended,
        .reserved = {cfg ? cfg->channel : 0, 0, 0}, /* byte 13: endpoint */
    };
    bstp_cfg_ack_ext_t ext = {0};
    channel_ctx_t *ctx = channel_context(ack.reserved[0]);
    if (ctx != NULL && ctx->can_lock != NULL &&
        xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) == pdTRUE) {
        if (channel_ready(ctx)) {
            mcp2518fd_t *dev = channel_device(ctx);
            ext.ctrl_type = mcp2518fd_get_ctrl_type(dev);
            ext.ctrl_mode = mcp2518fd_get_ctrl_mode(dev);
            ext.filter_count = (uint8_t)mcp2518fd_get_filter_count(dev);
            ext.opt_flags = channel_options(ctx);
            uint32_t nbcfg = 0, dbcfg = 0;
            (void)mcp2518fd_get_active_timing(dev, &nbcfg, &dbcfg);
            ext.arb_nbcfg = nbcfg;
            ext.data_nbcfg = dbcfg;
        }
        xSemaphoreGive(ctx->can_lock);
    }
    uint8_t payload[sizeof(ack) + sizeof(ext)];
    memcpy(payload, &ack, sizeof(ack));
    memcpy(payload + sizeof(ack), &ext, sizeof(ext));
    send_packet(MSG_CFG_ACK, seq, payload, sizeof(payload));
}

static void send_cfg_info(uint16_t seq, uint8_t channel)
{
    uint8_t payload[32] = {0};
    payload[28] = channel;              /* formerly reserved */
    channel_ctx_t *ctx = channel_context(channel);
    if (ctx != NULL) {
        const uint32_t caps = CAP_RAW_TIMING | CAP_HW_FILTER | CAP_CLASSIC |
            CAP_ISO_FD | CAP_NON_ISO_FD | CAP_LISTEN_ONLY | CAP_ECHO_TX |
            CAP_AUTO_STATS | CAP_CYC_PAUSE | CAP_NO_COMPENSATION |
            CAP_E2E_PRETX | CAP_TYPED_STATS | CAP_TX_ACK | CAP_CFG_GET |
            CAP_E2E_MASK;
        /* Capabilities describe this SKU, not transient controller readiness. */
        put_u32(payload, caps);
        payload[11] = channel_options(ctx);
        if (ctx->can_lock != NULL &&
            xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) == pdTRUE) {
            if (channel_ready(ctx)) {
                mcp2518fd_t *dev = channel_device(ctx);
                uint32_t nbcfg = 0, dbcfg = 0;
                uint8_t tdc_mode = 0;
                int8_t tdc_offset = 0;
                (void)mcp2518fd_get_active_timing(dev, &nbcfg, &dbcfg);
                (void)mcp2518fd_get_tdc(dev, &tdc_mode, &tdc_offset);
                payload[4] = mcp2518fd_get_ctrl_type(dev);
                payload[5] = mcp2518fd_get_ctrl_mode(dev);
                payload[6] = mcp2518fd_is_raw_timing(dev) ? 1 : 0;
                payload[7] = mcp2518fd_sample_point(dev);
                payload[8] = tdc_mode;
                payload[9] = (uint8_t)tdc_offset;
                payload[10] = (uint8_t)mcp2518fd_get_filter_count(dev);
                put_u32(payload + 12, mcp2518fd_arb_kbps(dev));
                put_u32(payload + 16, mcp2518fd_data_kbps(dev));
                put_u32(payload + 20, nbcfg);
                put_u32(payload + 24, dbcfg);
            }
            xSemaphoreGive(ctx->can_lock);
        }
    }
    send_packet(MSG_CFG_INFO, seq, payload, sizeof(payload));
}

static bool tlv_add(uint8_t *buffer, uint16_t *used, uint8_t type,
                    const void *value, uint8_t length)
{
    if ((uint32_t)*used + 2u + length > BSTP_MAX_PAYLOAD) {
        return false;
    }
    buffer[(*used)++] = type;
    buffer[(*used)++] = length;
    if (length != 0 && value != NULL) {
        memcpy(&buffer[*used], value, length);
    }
    *used = (uint16_t)(*used + length);
    return true;
}

static void send_device_info(uint16_t seq)
{
    uint8_t payload[BSTP_MAX_PAYLOAD];
    uint16_t used = 4;
    payload[0] = 1;                                  /* TLV version */
    payload[1] = (uint8_t)ENDPOINT_COUNT;
    payload[2] = 0;
    payload[3] = 0;

    static const char model[] = "BusSpy CAN-FD";
    static const char hw_version[] = HW_VERSION;
    static const char hw_profile[] = HW_PROFILE;
    static const char power_policy[] = POWER_POLICY;
    (void)tlv_add(payload, &used, DEVT_MODEL, model,
                  (uint8_t)(sizeof(model) - 1));
    (void)tlv_add(payload, &used, DEVT_HW_VERSION, hw_version,
                  (uint8_t)(sizeof(hw_version) - 1));
    (void)tlv_add(payload, &used, DEVT_HW_PROFILE, hw_profile,
                  (uint8_t)(sizeof(hw_profile) - 1));
    const esp_app_desc_t *desc = esp_app_get_description();
    (void)tlv_add(payload, &used, DEVT_FIRMWARE, desc->version,
                  (uint8_t)strlen(desc->version));
    (void)tlv_add(payload, &used, DEVT_POWER_POLICY, power_policy,
                  (uint8_t)(sizeof(power_policy) - 1));

    uint8_t mac[6] = {0};
    char serial[13] = {0};
    if (esp_read_mac(mac, ESP_MAC_WIFI_STA) == ESP_OK) {
        snprintf(serial, sizeof(serial), "%02X%02X%02X%02X%02X%02X",
                 mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
        (void)tlv_add(payload, &used, DEVT_SERIAL, serial,
                      (uint8_t)strlen(serial));
    }

    for (size_t i = 0; i < ENDPOINT_COUNT; i++) {
        const bstp_endpoint_desc_t *endpoint = &s_endpoints[i];
        uint8_t descriptor[16 + 64] = {0};
        descriptor[0] = endpoint->id;
        descriptor[1] = endpoint->bus_type;
        descriptor[2] = endpoint->present ? 1 : 0;
        descriptor[3] = endpoint->mode_bits;
        put_u32(descriptor + 4, endpoint->max_arb_kbps);
        put_u32(descriptor + 8, endpoint->max_data_kbps);
        descriptor[12] = (uint8_t)(endpoint->feature_bits & 0xFF);
        descriptor[13] = (uint8_t)(endpoint->feature_bits >> 8);
        uint8_t label_len = (uint8_t)strlen(endpoint->label);
        if (label_len > sizeof(descriptor) - 16) {
            label_len = (uint8_t)(sizeof(descriptor) - 16);
        }
        descriptor[14] = label_len;
        memcpy(descriptor + 16, endpoint->label, label_len);
        if (!tlv_add(payload, &used, DEVT_ENDPOINT, descriptor,
                     (uint8_t)(16 + label_len))) {
            break;
        }
    }
    send_packet(MSG_DEVICE_INFO, seq, payload, used);
}

static void handle_cfg_set(const uint8_t *payload, uint16_t length,
                           uint16_t seq)
{
    if (length < sizeof(bstp_cfg_t)) {
        bstp_cfg_t empty = {.channel = length != 0 ? payload[0] : UINT8_MAX};
        send_cfg_ack(seq, 1, &empty, -1);
        return;
    }
    bstp_cfg_t cfg;
    memcpy(&cfg, payload, sizeof(cfg));
    channel_ctx_t *ctx = channel_context(cfg.channel);
    if (ctx == NULL || cfg.tdc_mode > MCP_TDC_MANUAL) {
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }
    if (ctx->can_lock == NULL ||
        xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) != pdTRUE) {
        send_cfg_ack(seq, 2, &cfg, -1);
        return;
    }
    if (!channel_ready(ctx)) {
        xSemaphoreGive(ctx->can_lock);
        send_cfg_ack(seq, 2, &cfg, -1);
        return;
    }
    mcp2518fd_t *dev = channel_device(ctx);
    bstp_cfg_ext_t ext = {0};
    if (length >= sizeof(cfg) + sizeof(ext)) {
        memcpy(&ext, payload + sizeof(cfg), sizeof(ext));
    } else {
        ext.ctrl_type = mcp2518fd_get_ctrl_type(dev);
        ext.ctrl_mode = mcp2518fd_get_ctrl_mode(dev);
        ext.opt_flags = channel_options(ctx);
    }
    if ((ext.timing_mode == 0 && cfg.sample_point == 0) ||
        ext.ctrl_type > MCP_CTRL_NON_ISO_FD ||
        ext.ctrl_mode > MCP_MODE_INTERNAL_LOOPBACK || ext.timing_mode > 1) {
        xSemaphoreGive(ctx->can_lock);
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }

    esp_err_t err = ESP_OK;
    if (ext.ctrl_type != mcp2518fd_get_ctrl_type(dev)) {
        err = mcp2518fd_set_ctrl_type(dev, ext.ctrl_type);
    }
    if (err == ESP_OK && ext.ctrl_mode != mcp2518fd_get_ctrl_mode(dev)) {
        err = mcp2518fd_set_ctrl_mode(dev, ext.ctrl_mode);
    }
    if (err == ESP_OK) {
        if (ext.timing_mode == 1) {
            err = mcp2518fd_set_raw_timing(dev, ext.arb_nbcfg, ext.data_nbcfg);
        } else {
            err = mcp2518fd_set_bitrate(dev, cfg.arb_kbps, cfg.data_kbps,
                                       cfg.sample_point);
        }
    }
    if (err == ESP_OK) {
        err = mcp2518fd_set_tdc(dev, cfg.tdc_mode, cfg.tdc_offset);
    }
    if (err == ESP_OK) {
        portENTER_CRITICAL(&s_state_mux);
        ctx->opt_flags = ext.opt_flags & (CFG_OPT_ECHO_TX | CFG_OPT_AUTO_STATS);
        portEXIT_CRITICAL(&s_state_mux);
        uint8_t mode = 0;
        int8_t offset = 0;
        (void)mcp2518fd_get_tdc(dev, &mode, &offset);
        cfg.tdc_mode = mode;
        cfg.tdc_offset = offset;
        cfg.arb_kbps = mcp2518fd_arb_kbps(dev);
        cfg.data_kbps = mcp2518fd_data_kbps(dev);
        cfg.sample_point = mcp2518fd_sample_point(dev);
    }
    xSemaphoreGive(ctx->can_lock);
    send_cfg_ack(seq, err == ESP_OK ? 0 : 2, &cfg, -1);
}

static void handle_cfg_get(const uint8_t *payload, uint16_t length,
                           uint16_t seq)
{
    const uint8_t channel = length >= 1 ? payload[0] : 0;
    send_cfg_info(seq, channel);
}

static uint8_t e2e_crc8_zero(const uint8_t *data, size_t length)
{
    uint8_t crc = 0;
    for (size_t i = 0; i < length; i++) {
        crc ^= data[i];
        for (int bit = 0; bit < 8; bit++) {
            crc = (crc & 0x80) ? (uint8_t)((crc << 1) ^ 0x1D)
                               : (uint8_t)(crc << 1);
        }
    }
    return crc;
}

static bool e2e_write_bits(uint8_t *data, size_t length, uint16_t bit_offset,
                           uint8_t bits, uint32_t value)
{
    if ((uint32_t)bit_offset + bits > (uint32_t)length * 8u) {
        return false;
    }
    for (uint8_t i = 0; i < bits; i++) {
        const uint16_t bit = (uint16_t)(bit_offset + i);
        const uint8_t byte = (uint8_t)(bit / 8);
        const uint8_t mask = (uint8_t)(1u << (bit % 8));
        if ((value >> i) & 1u) {
            data[byte] |= mask;
        } else {
            data[byte] &= (uint8_t)~mask;
        }
    }
    return true;
}

static bool e2e_apply_group(channel_ctx_t *ctx, cyc_slot_t *slot, uint8_t index)
{
    if (index >= MAX_E2E_GROUPS) {
        return false;
    }
    e2e_group_t *group = &ctx->e2e[index];
    if (!group->used || group->profile == 0) {
        return true;
    }
    if (slot->frame.dlc > 64) {
        return false;
    }
    size_t length = group->data_length_bytes != 0
                        ? group->data_length_bytes : slot->frame.dlc;
    if (length > slot->frame.dlc || length < 2) {
        length = slot->frame.dlc;
    }
    if (length < 2) {
        return false;
    }
    const uint32_t counter_bits = group->counter_bits ? group->counter_bits : 4;
    uint32_t counter_end =
        (uint32_t)group->counter_offset_bits + counter_bits;
    if (group->data_id_mode == 3) {
        const uint32_t extra = (uint32_t)group->counter_offset_bits + 8u;
        if (extra > counter_end) {
            counter_end = extra;
        }
    }
    const uint32_t crc_end = (uint32_t)group->crc_offset_bits + 8u;
    /* The group may have been configured for a longer frame than this slot's
     * DLC: leave the payload untouched rather than writing a partial field. */
    if ((uint32_t)group->byte_offset >= length ||
        counter_end > (uint32_t)length * 8u ||
        crc_end > (uint32_t)length * 8u) {
        return false;
    }
    const uint32_t counter =
        group->counter % (group->counter_mod ? group->counter_mod : 15);
    (void)e2e_write_bits(slot->frame.data, length, group->counter_offset_bits,
                         (uint8_t)counter_bits, counter);
    uint8_t feed[80];
    size_t used = 0;
    const uint8_t mode = group->data_id_mode;
    if (group->profile == 11 || group->profile == 1) {
        if (mode == 3) {
            feed[used++] = (uint8_t)(group->data_id & 0xFF);
            feed[used++] = 0;
            (void)e2e_write_bits(slot->frame.data, length,
                                 (uint16_t)(group->counter_offset_bits + 4), 4,
                                 (group->data_id >> 8) & 0x0F);
        } else if (mode == 1 && group->profile == 1) {
            feed[used++] = (counter & 1)
                               ? (uint8_t)(group->data_id >> 8)
                               : (uint8_t)(group->data_id & 0xFF);
        } else if (mode == 2 && group->profile == 1) {
            feed[used++] = (uint8_t)(group->data_id & 0xFF);
        } else {
            feed[used++] = (uint8_t)(group->data_id & 0xFF);
            feed[used++] = (uint8_t)(group->data_id >> 8);
        }
        const uint8_t start = group->byte_offset;
        for (size_t i = (size_t)start + 1; i < length && used < sizeof(feed);
             i++) {
            feed[used++] = slot->frame.data[i];
        }
        const uint8_t crc = e2e_crc8_zero(feed, used);
        const uint16_t crc_bit = group->crc_offset_bits;
        if (crc_bit % 8 == 0) {
            const uint16_t byte = (uint16_t)(crc_bit / 8);
            if (byte < length) {
                slot->frame.data[byte] = crc;
            }
        } else {
            (void)e2e_write_bits(slot->frame.data, length, crc_bit, 8, crc);
        }
    }
    group->counter = (counter + 1) %
                     (group->counter_mod ? group->counter_mod : 15);
    return true;
}

static uint32_t e2e_apply(channel_ctx_t *ctx, cyc_slot_t *slot)
{
    if (!slot->e2e_mask) {
        return e2e_apply_group(ctx, slot, slot->e2e_idx) ? 0u : 1u;
    }
    uint32_t skipped = 0;
    const uint16_t mask = slot->e2e_idx & 0xFFFFu;
    for (uint8_t i = 0; i < MAX_E2E_GROUPS; i++) {
        if ((mask & (uint16_t)(1u << i)) != 0) {
            if (!ctx->e2e[i].used || !e2e_apply_group(ctx, slot, i)) {
                skipped++;
            }
        }
    }
    return skipped;
}

static bool e2e_entry_matches(const e2e_group_t *group,
                              const bstp_e2e_entry_t *entry)
{
    return group->used && group->profile == entry->profile &&
           group->counter_mod == (entry->counter_mod ? entry->counter_mod : 15) &&
           group->byte_offset == entry->byte_offset &&
           group->data_length_bytes == entry->data_length_bytes &&
           group->data_id == entry->data_id &&
           group->counter_offset_bits == entry->counter_offset_bits &&
           group->crc_offset_bits == entry->crc_offset_bits &&
           group->data_id_mode == entry->data_id_mode &&
           group->counter_bits == (entry->counter_bits ? entry->counter_bits : 4);
}

static void handle_e2e_set(const uint8_t *payload, uint16_t length)
{
    if (length < 4) {
        return;
    }
    /* Prefix byte 1 was reserved/zero in legacy channel-0 packets. */
    channel_ctx_t *ctx = channel_context(payload[1]);
    if (!channel_ready(ctx)) {
        return;
    }
    const uint8_t count = payload[0] > MAX_E2E_GROUPS
                              ? MAX_E2E_GROUPS : payload[0];
    if (length < 4u + (uint16_t)count * sizeof(bstp_e2e_entry_t)) {
        return;
    }
    uint16_t validation_offset = 4;
    for (uint8_t i = 0; i < count; i++) {
        bstp_e2e_entry_t entry;
        memcpy(&entry, payload + validation_offset, sizeof(entry));
        validation_offset += sizeof(entry);
        if ((entry.profile != 1 && entry.profile != 11) ||
            entry.counter_bits > 32 || entry.counter_offset_bits > 511 ||
            entry.byte_offset > 63 || entry.data_length_bytes > 64) {
            note_cyc_reject(ctx, "e2e config out of range");
            return;
        }
        const uint32_t coverage = entry.data_length_bytes != 0
                                      ? entry.data_length_bytes : 64u;
        const uint32_t max_bits = coverage * 8u;
        const uint32_t counter_bits =
            entry.counter_bits != 0 ? entry.counter_bits : 4u;
        uint32_t counter_end =
            (uint32_t)entry.counter_offset_bits + counter_bits;
        if (entry.data_id_mode == 3) {
            const uint32_t extra = (uint32_t)entry.counter_offset_bits + 8u;
            if (extra > counter_end) {
                counter_end = extra;
            }
        }
        const uint32_t crc_end = (uint32_t)entry.crc_offset_bits + 8u;
        if (coverage < 2 || (uint32_t)entry.byte_offset >= coverage ||
            counter_end > max_bits || crc_end > max_bits) {
            note_cyc_reject(ctx, "e2e config out of range");
            return;
        }
    }
    if (ctx->cyc_lock != NULL) {
        xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
    }
    uint32_t preserved_counters[MAX_E2E_GROUPS] = {0};
    bool preserved[MAX_E2E_GROUPS] = {false};
    uint8_t search_from = 0;
    uint16_t preserve_offset = 4;
    for (uint8_t i = 0; i < count; i++) {
        bstp_e2e_entry_t entry;
        memcpy(&entry, payload + preserve_offset, sizeof(entry));
        preserve_offset += sizeof(entry);
        for (uint8_t j = search_from; j < MAX_E2E_GROUPS; j++) {
            if (e2e_entry_matches(&ctx->e2e[j], &entry)) {
                preserved_counters[i] = ctx->e2e[j].counter;
                preserved[i] = true;
                search_from = (uint8_t)(j + 1);
                break;
            }
        }
    }
    memset(ctx->e2e, 0, sizeof(ctx->e2e));
    uint16_t offset = 4;
    for (uint8_t i = 0; i < count; i++) {
        if (offset + sizeof(bstp_e2e_entry_t) > length) {
            break;
        }
        bstp_e2e_entry_t entry;
        memcpy(&entry, payload + offset, sizeof(entry));
        offset += sizeof(entry);
        if (entry.profile != 1 && entry.profile != 11) {
            continue;
        }
        ctx->e2e[i].used = true;
        ctx->e2e[i].profile = entry.profile;
        ctx->e2e[i].counter_mod = entry.counter_mod ? entry.counter_mod : 15;
        ctx->e2e[i].byte_offset = entry.byte_offset;
        ctx->e2e[i].data_length_bytes = entry.data_length_bytes;
        ctx->e2e[i].data_id = entry.data_id;
        ctx->e2e[i].counter_offset_bits = entry.counter_offset_bits;
        ctx->e2e[i].crc_offset_bits = entry.crc_offset_bits;
        ctx->e2e[i].data_id_mode = entry.data_id_mode;
        ctx->e2e[i].counter_bits = entry.counter_bits ? entry.counter_bits : 4;
        ctx->e2e[i].counter = preserved[i] ? preserved_counters[i]
                                           : entry.counter_init;
    }
    if (ctx->cyc_lock != NULL) {
        xSemaphoreGive(ctx->cyc_lock);
    }
    ESP_LOGI(TAG, "CAN ep%u E2E pre-TX groups: %u", ctx->channel,
             (unsigned)count);
}

static void handle_filter_set(const uint8_t *payload, uint16_t length)
{
    if (length < 4) {
        return;
    }
    const uint8_t action = payload[0];
    const uint8_t target = payload[1];
    const uint8_t count = payload[2];
    const uint8_t channel = payload[3];
    channel_ctx_t *ctx = channel_context(channel);
    if (ctx == NULL || target != 0 || action > 2 ||
        (action != 2 && length < 4u + (uint16_t)count * 12u)) {
        /* Software filtering remains host-side. */
        return;
    }
    if (ctx->can_lock == NULL ||
        xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) != pdTRUE) {
        return;
    }
    if (!channel_ready(ctx)) {
        xSemaphoreGive(ctx->can_lock);
        return;
    }
    mcp2518fd_t *dev = channel_device(ctx);
    if (action == 2) {
        const esp_err_t clear_err = mcp2518fd_set_filters(dev, NULL, 0);
        if (clear_err == ESP_OK) {
            ctx->hw_filter_count = 0;
            uint32_t fltcon = 0, object = 0, mask = 0;
            (void)mcp2518fd_read_reg(dev, 0x1D0, &fltcon);
            (void)mcp2518fd_read_reg(dev, 0x1F0, &object);
            (void)mcp2518fd_read_reg(dev, 0x1F4, &mask);
            ESP_LOGI(TAG, "CAN ep%u filters cleared: con=%08lx obj=%08lx mask=%08lx",
                     ctx->channel, (unsigned long)fltcon,
                     (unsigned long)object, (unsigned long)mask);
        } else {
            ESP_LOGE(TAG, "CAN ep%u filters clear failed: %s",
                     ctx->channel, esp_err_to_name(clear_err));
        }
        xSemaphoreGive(ctx->can_lock);
        return;
    }
    mcp_filter_t previous[MAX_HW_FILTERS];
    memcpy(previous, ctx->hw_filters, sizeof(previous));
    const uint8_t previous_count = ctx->hw_filter_count;
    uint16_t offset = 4;
    for (uint8_t i = 0; i < count; i++) {
        if (offset + 12 > length) {
            break;
        }
        uint32_t id = get_u32(payload + offset);
        uint32_t mask = get_u32(payload + offset + 4);
        const uint8_t flags = payload[offset + 8];
        offset += 12;
        if (action == 1) {
            if (ctx->hw_filter_count < MAX_HW_FILTERS) {
                ctx->hw_filters[ctx->hw_filter_count].id = id & 0x1FFFFFFF;
                ctx->hw_filters[ctx->hw_filter_count].mask = mask & 0x1FFFFFFF;
                ctx->hw_filters[ctx->hw_filter_count].extended =
                    (flags & 0x01) != 0;
                ctx->hw_filter_count++;
            }
        } else if (action == 0) {
            for (uint8_t n = 0; n < ctx->hw_filter_count; n++) {
                if (id == 0 || ctx->hw_filters[n].id == (id & 0x1FFFFFFF)) {
                    memmove(&ctx->hw_filters[n], &ctx->hw_filters[n + 1],
                            (ctx->hw_filter_count - n - 1) *
                            sizeof(mcp_filter_t));
                    ctx->hw_filter_count--;
                    if (id != 0) {
                        break;
                    }
                    n--;
                }
            }
        }
    }
    if (mcp2518fd_set_filters(dev, ctx->hw_filters,
                              ctx->hw_filter_count) != ESP_OK) {
        memcpy(ctx->hw_filters, previous, sizeof(previous));
        ctx->hw_filter_count = previous_count;
    }
    ESP_LOGI(TAG, "CAN ep%u hardware filters: %u", ctx->channel,
             (unsigned)ctx->hw_filter_count);
    xSemaphoreGive(ctx->can_lock);
}

static void handle_calibrate(const uint8_t *payload, uint16_t length,
                             uint16_t seq)
{
    bstp_cfg_t cfg = {
        .arb_kbps = 500,
        .data_kbps = 2000,
        .sample_point = 80,
        .tdc_mode = MCP_TDC_OFF,
        .tdc_offset = 0,
    };
    if (length >= sizeof(cfg)) {
        memcpy(&cfg, payload, sizeof(cfg));
    } else {
        cfg.channel = length != 0 ? payload[0] : UINT8_MAX;
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }
    channel_ctx_t *ctx = channel_context(cfg.channel);
    if (ctx == NULL) {
        send_cfg_ack(seq, 1, &cfg, -1);
        return;
    }
    if (ctx->can_lock == NULL ||
        xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) != pdTRUE) {
        send_cfg_ack(seq, 2, &cfg, -1);
        return;
    }
    mcp2518fd_t *dev = channel_device(ctx);
    /* Calibration transmits test frames, so respect offline/listen-only. */
    if (!channel_can_transmit(ctx) ||
        mcp2518fd_set_bitrate(dev, cfg.arb_kbps, cfg.data_kbps,
                              cfg.sample_point) != ESP_OK) {
        xSemaphoreGive(ctx->can_lock);
        send_cfg_ack(seq, 2, &cfg, -1);
        return;
    }
    const int8_t best = mcp2518fd_calibrate_tdc(dev);
    xSemaphoreGive(ctx->can_lock);
    cfg.tdc_mode = best >= 0 ? MCP_TDC_MANUAL : MCP_TDC_OFF;
    cfg.tdc_offset = best >= 0 ? best : 0;
    send_cfg_ack(seq, best >= 0 ? 0 : 3, &cfg, best);
}

/* Caller holds cyc_lock. */
static void cyc_clear_table(channel_ctx_t *ctx)
{
    if (ctx->cyc != NULL) {
        heap_caps_free(ctx->cyc);
    }
    ctx->cyc = NULL;
    ctx->cyc_capacity = 0;
    ctx->cyc_count = 0;
    ctx->cyc_generation++;
    ctx->cyc_scan_limit = 0;
}

/* Caller holds cyc_lock. The table stays in internal RAM because the cyclic
 * task scans it at every deadline; growth only happens while configuring. */
static bool cyc_grow_table(channel_ctx_t *ctx)
{
    if (ctx->cyc_capacity >= MAX_CYC_SLOTS) {
        return false;
    }
    uint8_t capacity = (uint8_t)(ctx->cyc_capacity + CYC_SLOT_GROW_STEP);
    if (capacity > MAX_CYC_SLOTS) {
        capacity = MAX_CYC_SLOTS;
    }
    cyc_slot_t *grown = heap_caps_malloc((size_t)capacity * sizeof(*grown),
                                         MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    if (grown == NULL) {
        return false;
    }
    if (ctx->cyc != NULL) {
        memcpy(grown, ctx->cyc, (size_t)ctx->cyc_capacity * sizeof(*grown));
    }
    memset(grown + ctx->cyc_capacity, 0,
           (size_t)(capacity - ctx->cyc_capacity) * sizeof(*grown));
    heap_caps_free(ctx->cyc);
    ctx->cyc = grown;
    ctx->cyc_capacity = capacity;
    return true;
}

/* Highest used slot index plus one. A pass walks the slot table twice, so the
 * walk stops at the slots in use and this is recomputed on the rare mutations
 * that change which slots are used. Caller holds cyc_lock. */
static void cyc_refresh_scan_limit(channel_ctx_t *ctx)
{
    uint8_t limit = 0;
    for (int i = 0; i < ctx->cyc_capacity; i++) {
        if (ctx->cyc[i].used) {
            limit = (uint8_t)(i + 1);
        }
    }
    ctx->cyc_scan_limit = limit;
}

static void handle_cyc_set(const uint8_t *payload, uint16_t length)
{
    uint16_t offset = 0;
    while (offset + 12 + sizeof(bstp_frame_hdr_t) <= length) {
        const uint32_t period_us = get_u32(payload + offset);
        const uint16_t slot_id = (uint16_t)(payload[offset + 4] |
                                            (payload[offset + 5] << 8));
        const uint16_t e2e_idx = (uint16_t)(payload[offset + 6] |
                                            (payload[offset + 7] << 8));
        const uint8_t mode_flags = payload[offset + 9];
        const uint8_t op = payload[offset + 10];
        bstp_frame_hdr_t header;
        memcpy(&header, payload + offset + 12, sizeof(header));
        const uint16_t data_off = (uint16_t)(offset + 12 + sizeof(header));
        const uint16_t data_pad = (uint16_t)((header.len + 3u) & ~3u);
        if (header.len > 64 || data_off + data_pad > length) {
            note_proto_reject("truncated or oversized cyclic record", length);
            break;
        }
        const uint16_t record_len = (uint16_t)(12 + sizeof(header) +
                                  ((header.len + 3u) & ~3u));
        channel_ctx_t *ctx = channel_context(header.chn);
        if (ctx == NULL || op > CYC_OP_RESUME) {
            note_proto_reject("cyclic record for unknown endpoint or op",
                              length);
            offset = (uint16_t)(offset + record_len);
            continue;
        }
        if (!channel_ready(ctx)) {
            note_cyc_reject(ctx, "channel not ready");
            offset = (uint16_t)(offset + record_len);
            continue;
        }
        const int64_t now = clock_sync_channel_valid(ctx->physical_index)
                                ? timebase_now_mcp() : 0;
        if (ctx->cyc_lock != NULL) {
            xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
        }
        cyc_slot_t *slot = NULL;
        for (int i = 0; i < ctx->cyc_scan_limit; i++) {
            if (ctx->cyc[i].used && ctx->cyc[i].channel == header.chn &&
                ctx->cyc[i].slot_id == slot_id) {
                slot = &ctx->cyc[i];
                break;
            }
        }
        const bool delete = (op == CYC_OP_DELETE) || period_us == 0;
        if (delete) {
            if (slot != NULL) {
                slot->used = false;
                ctx->cyc_count--;
                if (ctx->cyc_count == 0) {
                    cyc_clear_table(ctx);
                }
            }
        } else {
            if (slot == NULL && op == CYC_OP_SET) {
                if (ctx->cyc_count >= MAX_CYC_SLOTS) {
                    note_cyc_reject(ctx, "slot table full");
                } else {
                    if (ctx->cyc_count == ctx->cyc_capacity &&
                        !cyc_grow_table(ctx)) {
                        note_cyc_reject(ctx, "slot table allocation failed");
                    }
                    for (int i = 0; i < ctx->cyc_capacity; i++) {
                        if (!ctx->cyc[i].used) {
                            slot = &ctx->cyc[i];
                            memset(slot, 0, sizeof(*slot));
                            slot->used = true;
                            slot->channel = header.chn;
                            slot->slot_id = slot_id;
                            slot->next_due_mcp_us = now > 0 ? now + period_us : 0;
                            ctx->cyc_count++;
                            break;
                        }
                    }
                }
            } else if (slot == NULL) {
                note_cyc_reject(ctx, "unknown slot");
            }
            if (slot != NULL) {
                if (op == CYC_OP_PAUSE) {
                    slot->paused = true;
                } else if (op == CYC_OP_RESUME) {
                    /* Re-enter the original phase grid at the first future
                     * slot instead of restarting from "now". */
                    slot->paused = false;
                    if (now > 0 && slot->period_us != 0 &&
                        slot->next_due_mcp_us > 0 &&
                        slot->next_due_mcp_us <= now) {
                        const int64_t skipped =
                            (now - slot->next_due_mcp_us) / slot->period_us + 1;
                        slot->next_due_mcp_us += skipped * slot->period_us;
                    }
                } else {
                    slot->period_us = period_us;
                    slot->e2e_idx = e2e_idx;
                    slot->precise = payload[offset + 8] != 0;
                    slot->defer_counted = false;
                    slot->no_comp =
                        (mode_flags & CYC_FLAG_NO_COMPENSATION) != 0;
                    slot->e2e_mask =
                        (mode_flags & CYC_FLAG_E2E_MASK) != 0;
                    slot->frame.id = header.raw_id & 0x1FFFFFFF;
                    slot->frame.dlc = header.len;
                    slot->frame.extended = (header.raw_id & ID_IDE) != 0;
                    slot->frame.rtr = (header.raw_id & ID_RTR) != 0;
                    slot->frame.fd = (header.flags & F_FD) != 0;
                    slot->frame.brs = (header.flags & F_BRS) != 0;
                    slot->frame.esi = (header.flags & F_ESI) != 0;
                    memcpy(slot->frame.data, payload + data_off, header.len);
                }
            }
        }
        ctx->cyc_generation++;
        cyc_refresh_scan_limit(ctx);
        if (ctx->cyc_lock != NULL) {
            xSemaphoreGive(ctx->cyc_lock);
        }
        offset = (uint16_t)(offset + record_len);
    }
}

static void disarm_cyclic_deadlines(channel_ctx_t *ctx)
{
    xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
    for (int i = 0; i < ctx->cyc_scan_limit; i++) {
        ctx->cyc[i].next_due_mcp_us = 0;
    }
    xSemaphoreGive(ctx->cyc_lock);
}

/* Called before and after a TBC reset, even if the reset fails. A master
 * reset invalidates both clock mappings, but does not delete CAN2 slots,
 * E2E state or counters. Sampling/re-establishment belongs to main. */
static void invalidate_channel_time(channel_ctx_t *ctx)
{
    clock_sync_invalidate(ctx->physical_index);
    disarm_cyclic_deadlines(ctx);
    if (ctx->physical_index == 0 && CAN_CHANNEL_COUNT > 1) {
        disarm_cyclic_deadlines(&s_channels[1]);
    }
}

static uint32_t sat_add_u32(uint32_t base, uint32_t add)
{
    const uint32_t sum = base + add;
    return sum < base ? UINT32_MAX : sum;
}

static void note_proto_reject(const char *reason, uint16_t length)
{
    uint32_t count;
    portENTER_CRITICAL(&s_state_mux);
    s_proto_reject = sat_add_u32(s_proto_reject, 1);
    count = s_proto_reject;
    portEXIT_CRITICAL(&s_state_mux);
    if (count <= 4 || (count & 0xFFu) == 0) {
        ESP_LOGW(TAG, "packet refused before dispatch (%lu total): %s len=%u",
                 (unsigned long)count, reason, (unsigned)length);
    }
}

static void note_cyc_reject(channel_ctx_t *ctx, const char *reason)
{
    if (ctx == NULL) {
        note_proto_reject(reason, 0);
        return;
    }
    uint32_t count;
    portENTER_CRITICAL(&s_state_mux);
    ctx->stats.cyc_reject = sat_add_u32(ctx->stats.cyc_reject, 1);
    count = ctx->stats.cyc_reject;
    portEXIT_CRITICAL(&s_state_mux);
    if (count <= 4 || (count & 0xFFu) == 0) {
        ESP_LOGW(TAG, "CAN ep%u cyclic record refused (%lu total): %s",
                 ctx->channel, (unsigned long)count, reason);
    }
}

/* Called with can_lock held once the TXQ is known to be empty, or right after
 * a flush: every frame the cyclic task recorded as in flight either left the
 * bus or is gone, and nothing else can be queued in between because every TXQ
 * writer serializes on can_lock. A flush also drops the bus probe's frame, so
 * settling the record as dropped on a flush is the conservative choice: a
 * frame that is not proven to have left the bus is never reported as sent. */
static void cyc_settle_inflight(channel_ctx_t *ctx, bool dropped)
{
    mcp2518fd_frame_t echo_frames[CYC_INFLIGHT_MAX];
    size_t echo_count = 0;
    while (true) {
        bool has_jitter = false;
        uint32_t jitter_us = 0;
        mcp2518fd_frame_t frame = {0};
        xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
        if (ctx->inflight_count == 0) {
            xSemaphoreGive(ctx->cyc_lock);
            break;
        }
        has_jitter = ctx->inflight[ctx->inflight_head].has_jitter;
        jitter_us = ctx->inflight[ctx->inflight_head].jitter_us;
        frame = ctx->inflight[ctx->inflight_head].frame;
        ctx->inflight_head = (uint8_t)((ctx->inflight_head + 1) % CYC_INFLIGHT_MAX);
        ctx->inflight_count--;
        xSemaphoreGive(ctx->cyc_lock);
        if (dropped) {
            portENTER_CRITICAL(&s_state_mux);
            ctx->stats.cyc_drop = sat_add_u32(ctx->stats.cyc_drop, 1);
            portEXIT_CRITICAL(&s_state_mux);
            continue;
        }
        echo_frames[echo_count] = frame;
        echo_count++;
        const uint32_t busy_us = frame_bus_time(&frame);
        portENTER_CRITICAL(&s_state_mux);
        ctx->stats.tx_frames = sat_add_u32(ctx->stats.tx_frames, 1);
        ctx->stats.bus_busy_us += busy_us;
        if (has_jitter) {
            ctx->stats.jitter_us[ctx->stats.jitter_index] = jitter_us;
            ctx->stats.jitter_index = (ctx->stats.jitter_index + 1) % JITTER_SAMPLES;
            if (ctx->stats.jitter_count < JITTER_SAMPLES) {
                ctx->stats.jitter_count++;
            }
        }
        portEXIT_CRITICAL(&s_state_mux);
    }
    if (echo_count != 0) {
        rgb_status_note_tx();
        const int64_t echo_start_us = esp_timer_get_time();
        bstp_link_send_tx_batch(echo_frames, echo_count, ctx->channel);
        const int64_t echo_us = esp_timer_get_time() - echo_start_us;
        portENTER_CRITICAL(&s_state_mux);
        ctx->stats.cyc_echo_us += (uint32_t)echo_us;
        if ((uint64_t)echo_us > ctx->stats.cyc_echo_max_us) {
            ctx->stats.cyc_echo_max_us = (uint32_t)echo_us;
        }
        portEXIT_CRITICAL(&s_state_mux);
    }
}

/* Error-passive or bus-off on either counter, or a failed bus probe: the
 * controller cannot get a frame acknowledged, so keeping the cyclic schedule
 * running only grows the miss counter without bound. */
static bool channel_suspended(channel_ctx_t *ctx)
{
    const int64_t now_us = esp_timer_get_time();
    bool ctrl_fault = false;
    bool bus_fault = false;
    portENTER_CRITICAL(&s_state_mux);
    ctrl_fault = ctx->ctrl_fault;
    bus_fault = ctx->stats.bus_fault;
    portEXIT_CRITICAL(&s_state_mux);
    if (now_us - ctx->cyc_ctrl_check_us < CYC_CTRL_CHECK_US) {
        return bus_fault || ctrl_fault;
    }
    uint32_t trec = 0;
    if (channel_can_transmit(ctx)) {
        mcp2518fd_t *dev = channel_device(ctx);
        if (dev != NULL) {
            trec = mcp2518fd_trec(dev);
        }
    }
    ctrl_fault = (trec & ((1u << 21) | (1u << 22))) != 0 ||
                 (trec & 0xFFu) >= 128u || ((trec >> 8) & 0xFFu) >= 128u;
    ctx->cyc_ctrl_check_us = now_us;
    portENTER_CRITICAL(&s_state_mux);
    ctx->ctrl_fault = ctrl_fault;
    portEXIT_CRITICAL(&s_state_mux);
    return bus_fault || ctrl_fault;
}

static bool cyc_update_suspend(channel_ctx_t *ctx)
{
    const bool suspended = channel_suspended(ctx);
    const int64_t now_us = esp_timer_get_time();
    bool was = false;
    portENTER_CRITICAL(&s_state_mux);
    was = ctx->cyc_suspended;
    ctx->cyc_suspended = suspended;
    if (suspended && !was) {
        ctx->stats.cyc_suspend_count =
            sat_add_u32(ctx->stats.cyc_suspend_count, 1);
        if (ctx->stats.bus_fault) {
            ctx->stats.cyc_suspend_bus_count++;
        }
        if (ctx->ctrl_fault) {
            ctx->stats.cyc_suspend_ctrl_count++;
        }
        ctx->cyc_suspend_since_us = now_us;
    } else if (suspended && ctx->cyc_suspend_since_us != 0) {
        const int64_t held_us = now_us - ctx->cyc_suspend_since_us;
        if (held_us > 0) {
            const uint32_t add = held_us > (int64_t)UINT32_MAX
                                     ? UINT32_MAX : (uint32_t)held_us;
            ctx->stats.cyc_suspend_us =
                sat_add_u32(ctx->stats.cyc_suspend_us, add);
        }
        ctx->cyc_suspend_since_us = now_us;
    } else if (!suspended && was) {
        ctx->cyc_suspend_since_us = 0;
    }
    portEXIT_CRITICAL(&s_state_mux);
    if (suspended == was) {
        return suspended;
    }
    if (suspended) {
        if (xSemaphoreTake(ctx->can_lock, CAN_SEND_WAIT) == pdTRUE) {
            (void)mcp2518fd_txq_flush(channel_device(ctx));
            cyc_settle_inflight(ctx, true);
            xSemaphoreGive(ctx->can_lock);
        }
        disarm_cyclic_deadlines(ctx);
        cyc_due_store(ctx, 0);
        ESP_LOGW(TAG, "CAN ep%u cyclic sending suspended: no acknowledge",
                 ctx->channel);
    } else {
        disarm_cyclic_deadlines(ctx);
        ESP_LOGW(TAG, "CAN ep%u cyclic sending resumed", ctx->channel);
    }
    return suspended;
}

/* A healthy channel that is already sending cyclic frames proves the bus on its
 * own: a frame only leaves the TXQ after the controller saw an acknowledge. A
 * probe on top of that takes can_lock and a TXQ object, which is enough to push
 * a 1 ms slot past its deadline, so the probe stands down while the channel is
 * healthy and comes back as soon as anything looks wrong. */
static bool cyclic_traffic_proves_bus(channel_ctx_t *ctx)
{
    bool healthy = false;
    portENTER_CRITICAL(&s_state_mux);
    healthy = ctx->stats.bus_probe_seen && ctx->stats.bus_probe_fail == 0 &&
              !ctx->stats.bus_fault && !ctx->ctrl_fault && !ctx->cyc_suspended;
    portEXIT_CRITICAL(&s_state_mux);
    if (!healthy) {
        return false;
    }
    bool sending = false;
    xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
    for (int i = 0; i < ctx->cyc_scan_limit; i++) {
        if (ctx->cyc[i].used && !ctx->cyc[i].paused) {
            sending = true;
            break;
        }
    }
    xSemaphoreGive(ctx->cyc_lock);
    return sending;
}

static void poll_bus_health(channel_ctx_t *ctx)
{
    if (cyclic_traffic_proves_bus(ctx)) {
        return;
    }
    bool probed = false;
    esp_err_t err = ESP_OK;
    if (xSemaphoreTake(ctx->can_lock, CAN_SEND_WAIT) == pdTRUE) {
        if (!channel_can_transmit(ctx)) {
            err = ESP_ERR_INVALID_STATE;
            portENTER_CRITICAL(&s_state_mux);
            ctx->stats.bus_probe_fail = 0;
            ctx->stats.bus_probe_seen = false;
            ctx->stats.bus_fault = false;
            portEXIT_CRITICAL(&s_state_mux);
        } else {
            mcp2518fd_frame_t probe = {
                .id = BUS_PROBE_ID, .dlc = 0, .extended = false, .fd = false,
            };
            uint32_t address = 0;
            /* Serializing on an empty queue settles whatever the cyclic task
             * left in flight instead of flushing it behind a failed probe. */
            err = mcp2518fd_txq_reserve_when_empty(
                channel_device(ctx), BUS_PROBE_QUEUE_WAIT_US, &address);
            if (err == ESP_OK) {
                cyc_settle_inflight(ctx, false);
                err = mcp2518fd_send_queued_at(channel_device(ctx),
                                               &probe, address);
                probed = err == ESP_OK;
            } else if (err == ESP_ERR_INVALID_STATE) {
                /* A message that already failed was found and the queue had
                 * to be dropped. No probe was sent, so force a fresh probe on
                 * the next poll instead of charging this as a probe failure. */
                cyc_settle_inflight(ctx, true);
                portENTER_CRITICAL(&s_state_mux);
                ctx->stats.bus_probe_seen = false;
                portEXIT_CRITICAL(&s_state_mux);
            }
        }
        /* Waiting for the frame to leave the controller used to happen
         * under can_lock, and a probe that lost arbitration to cyclic
         * traffic held the cyclic task past its deadline. */
        xSemaphoreGive(ctx->can_lock);
    } else {
        err = ESP_ERR_TIMEOUT;
    }
    if (probed && err == ESP_OK) {
        err = mcp2518fd_txq_drain_result(channel_device(ctx),
                                         BUS_PROBE_DRAIN_WAIT_US);
    }
    /* A drain that runs out of time says nothing about the probe frame: the
     * cyclic task queues behind it, so the window now covers their frames
     * as well. Counting it as a failed probe suspends cyclic sending on a
     * healthy bus. A transmission that really failed still shows up, as a
     * message the next reserve has to drop and on the error counters. */
    const bool inconclusive = err == ESP_ERR_TIMEOUT;
    portENTER_CRITICAL(&s_state_mux);
    ctx->stats.bus_probe_last_err = (uint32_t)err;
    if (probed && err == ESP_OK) {
        ctx->stats.bus_probe_ok++;
    } else if (probed && inconclusive) {
        ctx->stats.bus_probe_timeout++;
    } else if (probed) {
        ctx->stats.bus_probe_bad++;
    } else {
        ctx->stats.bus_probe_skip++;
    }
    if (probed && !inconclusive) {
        ctx->stats.bus_probe_seen = true;
        if (err == ESP_OK) {
            ctx->stats.bus_probe_fail = 0;
            ctx->stats.bus_fault = false;
        } else {
            ctx->stats.bus_probe_fail++;
            if (ctx->stats.bus_probe_fail >= BUS_PROBE_FAIL_LIMIT) {
                ctx->stats.bus_fault = true;
            }
        }
        const bool recover =
            ctx->stats.bus_probe_fail >= BUS_PROBE_RECOVER_LIMIT;
        portEXIT_CRITICAL(&s_state_mux);
        if (recover) {
            ESP_LOGW(TAG, "CAN ep%u probes failing; resetting controller",
                     ctx->channel);
            if (xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) == pdTRUE) {
                cyc_settle_inflight(ctx, true);
                invalidate_channel_time(ctx);
                const esp_err_t reset = mcp2518fd_reset(channel_device(ctx));
                invalidate_channel_time(ctx);
                if (reset == ESP_OK) {
                    portENTER_CRITICAL(&s_state_mux);
                    ctx->stats.bus_probe_fail = 0;
                    portEXIT_CRITICAL(&s_state_mux);
                }
                xSemaphoreGive(ctx->can_lock);
            }
        }
    } else {
        portEXIT_CRITICAL(&s_state_mux);
    }
}

void bstp_link_poll_bus_health(void)
{
    static int64_t next_probe_us;
    const int64_t now_us = esp_timer_get_time();
    if (now_us < next_probe_us) {
        return;
    }
    next_probe_us = now_us + (int64_t)BUS_PROBE_PERIOD_MS * 1000;
    for (size_t i = 0; i < CAN_CHANNEL_COUNT; i++) {
        poll_bus_health(&s_channels[i]);
    }
}

static void IRAM_ATTR cyc_wake_timer(void *arg)
{
    channel_ctx_t *ctx = (channel_ctx_t *)arg;
    BaseType_t higher_priority_woken = pdFALSE;
    /* Dispatched from the timer ISR: going through the esp_timer task put a
     * whole task hop between the deadline and the cyclic task, and that hop
     * alone cost hundreds of microseconds under USB and CAN load. The ISR only
     * notifies; it must not take s_state_mux, which a task on the same core may
     * already hold. */
    if (ctx->cyc_measure_isr) {
        const uint32_t now32 = (uint32_t)esp_timer_get_time();
        const uint32_t late32 = now32 - ctx->cyc_armed_esp32;
        if (late32 > ctx->cyc_isr_late_max_us) {
            ctx->cyc_isr_late_max_us = late32;
        }
    }
    vTaskNotifyGiveFromISR(ctx->cyc_task, &higher_priority_woken);
    if (higher_priority_woken == pdTRUE) {
        portYIELD_FROM_ISR();
    }
}

static bool cyc_wait_until(channel_ctx_t *ctx, esp_timer_handle_t timer,
                           int64_t deadline_us, bool measure_isr)
{
    bool waited = false;
    while (true) {
        const int64_t delay_us = deadline_us - esp_timer_get_time();
        if (delay_us <= 0) {
            return waited;
        }
        ulTaskNotifyTake(pdTRUE, 0);
        esp_timer_stop(timer);
        ctx->cyc_measure_isr = measure_isr;
        ctx->cyc_armed_esp32 = (uint32_t)deadline_us;
        if (esp_timer_start_once(timer, (uint64_t)delay_us) != ESP_OK) {
            ctx->cyc_measure_isr = false;
            vTaskDelay(1);
            waited = true;
            continue;
        }
        waited = true;
        if (ulTaskNotifyTake(pdTRUE, portMAX_DELAY) == pdTRUE) {
            ctx->cyc_measure_isr = false;
            return waited;
        }
    }
}

static void cyc_note_max(channel_ctx_t *ctx, uint32_t *field, int64_t value)
{
    if (value <= 0) {
        return;
    }
    const uint32_t sample = value > UINT32_MAX ? UINT32_MAX : (uint32_t)value;
    portENTER_CRITICAL(&s_state_mux);
    if (sample > *field) {
        *field = sample;
    }
    portEXIT_CRITICAL(&s_state_mux);
}

static size_t poll_channel_rx(channel_ctx_t *ctx)
{
    mcp2518fd_frame_t rx_frames[RX_POLL_BATCH];
    size_t rx_count = 0;
    /* An unconfigured channel would otherwise spin on a controller that cannot
     * be locked, and the log flood starves the USB task that carries BSTP. */
    if (!channel_ready(ctx)) {
        return 0;
    }
    const int64_t due_esp = cyc_due_load(ctx);
    const int64_t until_due = due_esp - esp_timer_get_time();
    if (due_esp != 0 && until_due > 0 && until_due < CYC_RX_GUARD_US) {
        /* Do not start a controller read that would overlap a cyclic deadline. */
        esp_rom_delay_us((uint32_t)until_due);
    }
    while (rx_count < RX_POLL_BATCH) {
        if (xSemaphoreTake(ctx->can_lock, 0) != pdTRUE) {
            break;
        }
        const esp_err_t err = mcp2518fd_receive(channel_device(ctx),
                                                &rx_frames[rx_count]);
        xSemaphoreGive(ctx->can_lock);
        if (err != ESP_OK) {
            if (err != ESP_ERR_NOT_FOUND && err != ESP_ERR_INVALID_STATE) {
                ESP_LOGW(TAG, "CAN-FD RX error: %s", esp_err_to_name(err));
            }
            break;
        }
        rx_count++;
    }
    /* The timestamp conversion and the PSRAM queue write stay outside can_lock:
     * the cyclic task blocks on that lock, so every microsecond held here is
     * taken from its deadline. */
    for (size_t i = 0; i < rx_count; i++) {
        rx_frames[i].timestamp_us = clock_sync_local_to_master(
            ctx->physical_index, rx_frames[i].timestamp_us,
            rx_frames[i].timestamp_generation);
    }
    if (rx_count > 0) {
        rgb_status_note_rx();
        bstp_link_send_rx_batch(rx_frames, rx_count, ctx->channel);
    }
    return rx_count;
}

static void can_rx_task(void *arg)
{
    channel_ctx_t *ctx = (channel_ctx_t *)arg;
    while (true) {
        for (size_t batch = 0; batch < 4; batch++) {
            if (poll_channel_rx(ctx) < RX_POLL_BATCH) {
                break;
            }
        }
        /* Bound the drain slice so cyclic TX and BSTP always get CPU time,
         * even when the controller FIFO never becomes empty. */
        vTaskDelay(1);
    }
}

static void cyc_task(void *arg)
{
    channel_ctx_t *ctx = (channel_ctx_t *)arg;
    ctx->cyc_task = xTaskGetCurrentTaskHandle();
    const esp_timer_create_args_t timer_args = {
        .callback = cyc_wake_timer,
        .arg = ctx,
        .name = "cyc-wake",
        .dispatch_method = ESP_TIMER_ISR,
    };
    esp_timer_handle_t wake_timer = NULL;
    if (esp_timer_create(&timer_args, &wake_timer) != ESP_OK) {
        ESP_LOGE(TAG, "Could not create cyclic wake timer");
        return;
    }
    /* Lock order: can_lock -> cyc_lock -> short stats spinlock. */
    while (true) {
        if (!bstp_link_host_connected()) {
            cyc_due_store(ctx, 0);
            xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
            cyc_clear_table(ctx);
            /* Whatever is still on the controller belongs to a session that is
             * gone: it must never be echoed or counted into the next one. */
            ctx->inflight_head = 0;
            ctx->inflight_count = 0;
            xSemaphoreGive(ctx->cyc_lock);
            vTaskDelay(1);
            continue;
        }
        /* Stop the schedule while the bus cannot acknowledge instead of letting
         * the miss counter climb without bound. */
        if (cyc_update_suspend(ctx)) {
            cyc_due_store(ctx, 0);
            vTaskDelay(1);
            continue;
        }
        const int64_t now = timebase_now_mcp();
        if (!channel_can_transmit(ctx) || now == 0 ||
            !clock_sync_channel_valid(ctx->physical_index)) {
            /* Do not compare ESP time with MCP deadlines or catch up stale
             * slots in a burst when synchronization/bus service returns. */
            cyc_due_store(ctx, 0);
            disarm_cyclic_deadlines(ctx);
            vTaskDelay(1);
            continue;
        }

        int64_t earliest = INT64_MAX;
        xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
        for (int i = 0; i < ctx->cyc_scan_limit; i++) {
            cyc_slot_t *slot = &ctx->cyc[i];
            if (!slot->used || slot->paused || slot->period_us == 0) {
                continue;
            }
            if (slot->next_due_mcp_us == 0) {
                slot->next_due_mcp_us = now + slot->period_us;
            }
            if (slot->next_due_mcp_us < earliest) {
                earliest = slot->next_due_mcp_us;
            }
        }
        xSemaphoreGive(ctx->cyc_lock);
        const int64_t earliest_esp =
            earliest == INT64_MAX ? 0 : timebase_mcp_to_esp(earliest);
        cyc_due_store(ctx, earliest_esp);
        if (earliest_esp == 0) {
            vTaskDelay(1);
            continue;
        }
        const int64_t recheck_esp = esp_timer_get_time() + 1000;
        const int64_t armed_esp = earliest_esp < recheck_esp ? earliest_esp
                                                             : recheck_esp;
        const bool waited = cyc_wait_until(ctx, wake_timer, armed_esp, true);
        uint8_t due_slots[MAX_CYC_SLOTS];
        uint8_t due_count = 0;
        /* The budget covers this pass only. A late pass that skipped the wait
         * above must not inherit the previous pass's timestamp, or it looks
         * over budget before it has done any work and is put to sleep. */
        const int64_t run_started_us = esp_timer_get_time();
        if (waited) {
            const int64_t wake_late_us = run_started_us - earliest_esp;
            cyc_note_max(ctx, &ctx->stats.cyc_late_max_us, wake_late_us);
        }
        /* One clock mapping and one controller-state sample per pass: every
         * extra spinlock or mutex round trip inside the slot loop is paid once
         * per frame, and a pass only needs the state it started with. */
        clock_sync_map_t map;
        const bool clock_ok = clock_sync_snapshot(ctx->physical_index, &map);
        const int64_t due_now_mcp =
            clock_ok ? clock_sync_map_esp_to_mcp(&map, esp_timer_get_time()) : 0;
        if (due_now_mcp == 0 || !channel_can_transmit(ctx) ||
            !bstp_link_host_connected()) {
            cyc_due_store(ctx, 0);
            disarm_cyclic_deadlines(ctx);
            vTaskDelay(1);
            continue;
        }
        uint32_t cyc_generation = 0;
        xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
        cyc_generation = ctx->cyc_generation;
        for (int i = 0; i < ctx->cyc_scan_limit; i++) {
            cyc_slot_t *slot = &ctx->cyc[i];
            if (slot->used && !slot->paused && slot->period_us != 0 &&
                slot->next_due_mcp_us != 0 &&
                due_now_mcp >= slot->next_due_mcp_us) {
                due_slots[due_count++] = (uint8_t)i;
            }
        }
        xSemaphoreGive(ctx->cyc_lock);
        const int64_t scan_done_us = esp_timer_get_time();
        /* Per-pass accumulators: the pass commits its counters in a single
         * critical section at the end instead of one per frame, which is what
         * the shared state spinlock used to cost. */
        int64_t acc_lock_us = 0, acc_wait_us = 0, acc_commit_us = 0;
        int64_t acc_send_us = 0;
        uint32_t max_lock_us = 0, max_wait_us = 0, max_commit_us = 0;
        uint32_t max_send_us = 0;
        uint32_t acc_tx_fail = 0, acc_miss = 0;
        uint32_t acc_drop = 0, acc_defer = 0, acc_e2e_skip = 0;
        /* 0 = this pass did not take the slot, 2 = committed or no longer due. */
        uint8_t taken[MAX_CYC_SLOTS];

        if (due_count > 0) {
            memset(taken, 0, sizeof(taken));
            const int64_t lock_start_us = esp_timer_get_time();
            bool locked =
                xSemaphoreTake(ctx->can_lock, CAN_SEND_WAIT) == pdTRUE;
            const int64_t lock_us = esp_timer_get_time() - lock_start_us;
            acc_lock_us += lock_us;
            if (lock_us > max_lock_us) max_lock_us = (uint32_t)lock_us;
            if (locked) {
                mcp2518fd_t *dev = channel_device(ctx);
                /* Frames this pass has queued but not yet proven sent. Read once
                 * per pass: only this task appends and the bus probe only ever
                 * settles, so a count that has gone stale can only be too high,
                 * which costs a drain wait and nothing else. */
                uint8_t queued = 0;
                xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
                queued = ctx->inflight_count;
                xSemaphoreGive(ctx->cyc_lock);
                for (uint8_t n = 0; n < due_count; n++) {
                    const int64_t now_us = esp_timer_get_time();
                    if (now_us - run_started_us >= CYC_PASS_CAP_US) {
                        break;
                    }
                    if (now_us - ctx->cyc_rx_last_send_us < CYC_RX_BURST_GAP_US &&
                        mcp2518fd_rx_fifo_half_full(dev)) {
                        /* Do not add another self-received frame until the RX
                         * task has drained the burst below half. */
                        cyc_due_store(ctx, 0);
                        xSemaphoreGive(ctx->can_lock);
                        const int64_t rx_wait_deadline =
                            esp_timer_get_time() + CYC_RX_HALF_WAIT_US;
                        while (mcp2518fd_rx_fifo_half_full(dev) &&
                               esp_timer_get_time() < rx_wait_deadline) {
                            vTaskDelay(1);
                        }
                        if (mcp2518fd_rx_fifo_half_full(dev)) {
                            /* RX did not drain: leave the rest of the pass for
                             * the next deadline instead of waiting forever. */
                            locked = false;
                            break;
                        }
                        locked = xSemaphoreTake(ctx->can_lock,
                                                CAN_SEND_WAIT) == pdTRUE;
                        if (!locked) {
                            break;
                        }
                    }
                    /* Rotating the start keeps a pass that cannot take every
                     * due slot from starving the same slots every time. */
                    const uint8_t due_index =
                        (uint8_t)((ctx->cyc_rr + n) % due_count);
                    const uint8_t slot_index = due_slots[due_index];

                    /* Queue behind the frame already on the controller while the
                     * record still has room, so preparing the next frame overlaps
                     * with the previous one going out. An empty queue is the only
                     * proof the controller offers that everything queued left the
                     * bus, and it settles the whole record; a message whose
                     * transmission already failed takes everything behind it
                     * down, which is settled as dropped. */
                    const int64_t wait_start_us = esp_timer_get_time();
                    uint32_t address = 0;
                    bool drained = false;
                    esp_err_t reserve;
                    if (queued >= CYC_INFLIGHT_MAX) {
                        /* The record is full: nothing more may be queued until
                         * the controller proves what is in it left the bus. */
                        reserve = mcp2518fd_txq_reserve_when_empty(
                            dev, CYC_TXQ_WAIT_US, &address);
                        drained = reserve == ESP_OK;
                    } else {
                        reserve = mcp2518fd_txq_reserve_when_free(
                            dev, CYC_TXQ_WAIT_US, &drained, &address);
                    }
                    const int64_t wait_us = esp_timer_get_time() - wait_start_us;
                    acc_wait_us += wait_us;
                    if (wait_us > max_wait_us) max_wait_us = (uint32_t)wait_us;
                    if (reserve == ESP_ERR_INVALID_STATE) {
                        cyc_settle_inflight(ctx, true);
                        queued = 0;
                        continue;
                    }
                    if (reserve != ESP_OK) {
                        /* Still busy: every remaining due slot keeps its
                         * deadline and is retried on a later pass. */
                        break;
                    }
                    if (drained) {
                        cyc_settle_inflight(ctx, false);
                        queued = 0;
                    }

                    const int64_t now_mcp =
                        clock_sync_map_esp_to_mcp(&map, esp_timer_get_time());
                    const int64_t commit_start_us = esp_timer_get_time();
                    xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
                    if (ctx->cyc_generation != cyc_generation ||
                        ctx->cyc == NULL || slot_index >= ctx->cyc_scan_limit) {
                        xSemaphoreGive(ctx->cyc_lock);
                        taken[n] = 2;
                        continue;
                    }
                    cyc_slot_t *slot = &ctx->cyc[slot_index];
                    if (now_mcp == 0 || !slot->used || slot->paused ||
                        slot->period_us == 0 || slot->next_due_mcp_us == 0 ||
                        now_mcp < slot->next_due_mcp_us) {
                        xSemaphoreGive(ctx->cyc_lock);
                        taken[n] = 2;
                        continue;
                    }
                    const int64_t due = slot->next_due_mcp_us;
                    const int64_t due_esp =
                        clock_sync_map_mcp_to_esp(&map, (uint64_t)due);
                    acc_e2e_skip += e2e_apply(ctx, slot);
                    slot->defer_counted = false;
                    if (slot->no_comp) {
                        slot->next_due_mcp_us = now_mcp + slot->period_us;
                    } else {
                        int64_t next = due + slot->period_us;
                        if (next <= now_mcp) {
                            /* Count every skipped period and stay on the phase grid. */
                            const uint32_t skipped =
                                (uint32_t)((now_mcp - next) / slot->period_us) + 1u;
                            slot->miss += skipped;
                            acc_miss += skipped;
                            next += (int64_t)skipped * slot->period_us;
                        }
                        slot->next_due_mcp_us = next;
                    }
                    mcp2518fd_frame_t frame = slot->frame;
                    xSemaphoreGive(ctx->cyc_lock);
                    const int64_t commit_us = esp_timer_get_time() - commit_start_us;
                    acc_commit_us += commit_us;
                    if (commit_us > max_commit_us) max_commit_us = (uint32_t)commit_us;

                    const int64_t send_start_us = esp_timer_get_time();
                    const esp_err_t err =
                        can_send_cyclic(ctx, &frame, due, address);
                    const int64_t send_us = esp_timer_get_time() - send_start_us;
                    acc_send_us += send_us;
                    if (send_us > max_send_us) max_send_us = (uint32_t)send_us;
                    if (err != ESP_OK) {
                        acc_tx_fail++;
                        acc_drop++;
                        continue;
                    }
                    taken[n] = 2;
                    /* The frame is on the controller but not yet on the bus:
                     * it is counted, echoed and timed only once an empty queue
                     * proves it left. */
                    xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
                    const uint8_t tail =
                        (uint8_t)((ctx->inflight_head + ctx->inflight_count) %
                                  CYC_INFLIGHT_MAX);
                    ctx->inflight[tail].frame = frame;
                    ctx->inflight[tail].has_jitter = due_esp != 0;
                    ctx->inflight[tail].jitter_us = due_esp != 0
                        ? (uint32_t)(send_start_us < due_esp
                                         ? due_esp - send_start_us
                                         : send_start_us - due_esp)
                        : 0;
                    ctx->inflight_count++;
                    xSemaphoreGive(ctx->cyc_lock);
                    queued++;
                    ctx->cyc_rx_last_send_us = send_start_us;
                }
                if (locked) {
                    xSemaphoreGive(ctx->can_lock);
                }

                /* A due slot this pass could not take is one deferred frame,
                 * counted once however many passes it stays overdue. */
                xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
                for (uint8_t n = 0; n < due_count; n++) {
                    if (taken[n] != 0) {
                        continue;
                    }
                    const uint8_t due_index =
                        (uint8_t)((ctx->cyc_rr + n) % due_count);
                    const uint8_t slot_index = due_slots[due_index];
                    if (ctx->cyc_generation != cyc_generation ||
                        ctx->cyc == NULL || slot_index >= ctx->cyc_scan_limit) {
                        continue;
                    }
                    cyc_slot_t *slot = &ctx->cyc[slot_index];
                    if (!slot->used || slot->defer_counted) {
                        continue;
                    }
                    slot->defer_counted = true;
                    acc_defer++;
                }
                xSemaphoreGive(ctx->cyc_lock);
            }
        }
        ctx->cyc_rr = (uint8_t)((ctx->cyc_rr + 1) % MAX_CYC_SLOTS);
        /* taskYIELD cannot schedule lower-priority RX during sustained overload,
         * and neither can spinning: a pass that arrives late never blocks in the
         * deadline wait above, so it has to give the RX tasks a slice itself. */
        const int64_t pass_us = esp_timer_get_time() - run_started_us;
        const bool over_budget = pass_us >= CYC_RUN_BUDGET_US;
        const bool yield_now = over_budget || !waited;
        portENTER_CRITICAL(&s_state_mux);
        channel_stats_t *stats = &ctx->stats;
        stats->cyc_lock_us += (uint32_t)acc_lock_us;
        stats->cyc_wait_us += (uint32_t)acc_wait_us;
        stats->cyc_commit_us += (uint32_t)acc_commit_us;
        stats->cyc_send_us += (uint32_t)acc_send_us;
        if (max_lock_us > stats->cyc_lock_max_us) {
            stats->cyc_lock_max_us = max_lock_us;
        }
        if (max_wait_us > stats->cyc_wait_max_us) {
            stats->cyc_wait_max_us = max_wait_us;
        }
        if (max_commit_us > stats->cyc_commit_max_us) {
            stats->cyc_commit_max_us = max_commit_us;
        }
        if (max_send_us > stats->cyc_send_max_us) {
            stats->cyc_send_max_us = max_send_us;
        }
        stats->tx_fail = sat_add_u32(stats->tx_fail, acc_tx_fail);
        stats->cyc_miss = sat_add_u32(stats->cyc_miss, acc_miss);
        stats->cyc_drop = sat_add_u32(stats->cyc_drop, acc_drop);
        stats->cyc_defer = sat_add_u32(stats->cyc_defer, acc_defer);
        stats->cyc_e2e_skip = sat_add_u32(stats->cyc_e2e_skip, acc_e2e_skip);
        if (due_count > 0) {
            stats->cyc_pass_count++;
            stats->cyc_work_us += (uint32_t)pass_us;
            stats->cyc_scan_us += (uint32_t)(scan_done_us - run_started_us);
        }
        if (yield_now) {
            stats->cyc_sleep_count++;
        }
        portEXIT_CRITICAL(&s_state_mux);
        if (yield_now) {
            const int64_t yield_until = esp_timer_get_time() + CYC_YIELD_US;
            (void)cyc_wait_until(ctx, wake_timer, yield_until, false);
        }
    }
}

static void send_stat(uint16_t seq, uint8_t channel)
{
    uint8_t payload[126] = {0};
    payload[75] = channel;
    channel_ctx_t *ctx = channel_context(channel);
    channel_stats_t stats = {0};
    uint32_t trec = 0, rx_drop = 0;
    uint32_t txq_flush = 0, txq_dropped = 0;
    uint32_t rx_std = 0, rx_ext = 0, rx_remote = 0, rx_fd = 0, rx_classic = 0;
    uint32_t cyc_active = 0;
    bool ready = false, offline = false, pending = false;
    const int64_t now_us = esp_timer_get_time();
    if (ctx != NULL) {
        if (ctx->can_lock != NULL &&
            xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) == pdTRUE) {
            ready = channel_ready(ctx);
            if (ready) {
                mcp2518fd_t *dev = channel_device(ctx);
                offline = mcp2518fd_is_offline(dev);
                trec = mcp2518fd_debug_trec(dev);
                rx_drop = mcp2518fd_get_rx_drop(dev);
                txq_flush = mcp2518fd_txq_flush_count(dev);
                txq_dropped = mcp2518fd_txq_dropped_frames(dev);
                mcp2518fd_get_rx_stats(dev, &rx_std, &rx_ext, &rx_remote,
                                       &rx_fd, &rx_classic);
                pending = mcp2518fd_rx_pending(dev);
            }
            portENTER_CRITICAL(&s_state_mux);
            stats = ctx->stats;
            ctx->stats.bus_busy_us = 0;
            ctx->stats.load_last_us = now_us;
            portEXIT_CRITICAL(&s_state_mux);
            xSemaphoreGive(ctx->can_lock);
        } else {
            /* A busy controller (e.g. calibration) must not prevent a safe
             * counter snapshot or cause us to query the other controller. */
            portENTER_CRITICAL(&s_state_mux);
            stats = ctx->stats;
            portEXIT_CRITICAL(&s_state_mux);
        }
    }

    uint32_t rx_depth = 0, echo_depth = 0;
    if (ctx != NULL) {
        xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
        for (int i = 0; i < ctx->cyc_scan_limit; i++) {
            if (ctx->cyc[i].used && !ctx->cyc[i].paused &&
                ctx->cyc[i].period_us != 0) {
                cyc_active++;
            }
        }
        xSemaphoreGive(ctx->cyc_lock);
        portENTER_CRITICAL(&s_rx_queues[ctx->physical_index].mux);
        const rx_queue_t *rx = &s_rx_queues[ctx->physical_index];
        rx_depth = rx->head - rx->tail;
        portEXIT_CRITICAL(&s_rx_queues[ctx->physical_index].mux);
        portENTER_CRITICAL(&s_tx_echo_queues[ctx->physical_index].mux);
        const rx_queue_t *echo = &s_tx_echo_queues[ctx->physical_index];
        echo_depth = echo->head - echo->tail;
        portEXIT_CRITICAL(&s_tx_echo_queues[ctx->physical_index].mux);
    }
    const uint32_t rx_overflow = rx_drop;
    rx_drop += stats.rx_queue_drop;
    const uint8_t tec = (uint8_t)((trec >> 8) & 0xFF);
    const uint8_t rec = (uint8_t)(trec & 0xFF);
    const bool controller_fault =
        (trec & ((1u << 21) | (1u << 20) | (1u << 19))) != 0;
    uint8_t err = 0;
    if (!ready) {
        err = 4;                                  /* unavailable/unknown */
    } else if (offline) {
        err = 3;
    } else if (stats.bus_fault || (controller_fault && stats.rx_frames == 0)) {
        err = 5;
    } else if (trec & (1u << 21)) {
        err = 3;
    } else if (trec & ((1u << 20) | (1u << 19)) || tec > 96 || rec > 96) {
        err = 2;
    } else if (tec > 0 || rec > 0) {
        err = 1;
    }
    uint32_t load = 0;
    if (stats.load_last_us != 0 && now_us > stats.load_last_us) {
        const uint64_t elapsed = (uint64_t)(now_us - stats.load_last_us);
        const uint64_t estimate = stats.bus_busy_us * 1000u / elapsed;
        load = estimate > 1000u ? 1000u : (uint32_t)estimate;
    }
    if (load > stats.peak_load_permille) {
        stats.peak_load_permille = load;
        portENTER_CRITICAL(&s_state_mux);
        if (ctx != NULL) ctx->stats.peak_load_permille = load;
        portEXIT_CRITICAL(&s_state_mux);
    }
    const int64_t master_now = ready &&
        clock_sync_channel_valid(ctx->physical_index) ? timebase_now_mcp() : 0;
    /* The host reads this field as device uptime and derives rates from it, so
     * it must not carry the master clock. */
    put_u64(payload, (uint64_t)now_us);
    put_u32(payload + 8, stats.rx_frames);
    put_u32(payload + 12, stats.tx_frames);
    put_u32(payload + 16, rx_drop);
    put_u32(payload + 20, stats.tx_fail);
    put_u32(payload + 24, cyc_active);
    put_u32(payload + 28, stats.cyc_miss);
    put_u32(payload + 32, jitter_p99(&stats));
    payload[36] = (uint8_t)(load & 0xFF);
    payload[37] = (uint8_t)(load >> 8);
    payload[38] = err;
    payload[39] = tec;
    payload[40] = rec;
    payload[42] = wifi_portal_is_enabled() ? 1 : 0;
    put_u32(payload + 43, stats.peak_load_permille);
    put_u32(payload + 47, rx_std);
    put_u32(payload + 51, rx_ext);
    put_u32(payload + 55, rx_remote);
    put_u32(payload + 59, rx_fd);
    put_u32(payload + 63, rx_classic);
    put_u32(payload + 67, stats.tx_echo_count);
    payload[71] = pending ? 1 : 0;
    payload[73] = (uint8_t)wifi_portal_get_tx_power();
    payload[76] = master_now > 0 ? 1 : 0;
    put_u32(payload + 77, stats.tx_echo_drop);
    put_u32(payload + 81, stats.rx_queue_drop);
    put_u32(payload + 85, rx_depth);
    put_u32(payload + 89, echo_depth);
    put_u32(payload + 93, rx_overflow);
    uint32_t proto_reject = 0;
    bool cyc_suspended = false, cyc_ctrl_fault = false;
    portENTER_CRITICAL(&s_state_mux);
    proto_reject = s_proto_reject;
    if (ctx != NULL) {
        cyc_suspended = ctx->cyc_suspended;
        cyc_ctrl_fault = ctx->ctrl_fault;
    }
    portEXIT_CRITICAL(&s_state_mux);
    put_u32(payload + 97, stats.cyc_defer);
    put_u32(payload + 101, stats.cyc_drop);
    put_u32(payload + 105, txq_flush);
    put_u32(payload + 109, txq_dropped);
    put_u32(payload + 113, stats.cyc_reject);
    put_u32(payload + 117, proto_reject);
    put_u32(payload + 121, stats.cyc_suspend_us / 1000u);
    payload[125] = (uint8_t)((cyc_suspended ? 1u : 0u) |
                             (cyc_ctrl_fault ? 2u : 0u));
    send_packet(MSG_STAT, seq, payload, sizeof(payload));
}

static void download_mode_task(void *arg)
{
    (void)arg;
    /* Give the CTRL_ACK time to leave the USB/UART queue, then reboot into
     * the ROM downloader.  Doing this in a task avoids holding the BSTP
     * receive path across esp_restart(). */
    vTaskDelay(pdMS_TO_TICKS(500));
    ESP_LOGW(TAG, "Rebooting into ROM download mode");
    vTaskDelay(pdMS_TO_TICKS(50));
    const esp_err_t usb_err = usb_link_stop();
    if (usb_err != ESP_OK) {
        ESP_LOGE(TAG, "Could not stop USB before download: %s",
                 esp_err_to_name(usb_err));
    }
    REG_SET_BIT(RTC_CNTL_OPTION1_REG, RTC_CNTL_FORCE_DOWNLOAD_BOOT);
    esp_restart();
    vTaskDelete(NULL);
}

static void send_ctrl_ack(uint16_t seq, uint8_t command, uint8_t status)
{
    const uint8_t payload[2] = {command, status};
    send_packet(MSG_CTRL_ACK, seq, payload, sizeof(payload));
}

/* Caller owns ctx->can_lock. Never reset the global RX packet sequence or
 * another endpoint's counters/E2E/slots for an endpoint RESET. */
static void reset_runtime_state(channel_ctx_t *ctx)
{
    xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
    for (int i = 0; i < MAX_E2E_GROUPS; i++) {
        ctx->e2e[i].counter = 0;
    }
    cyc_clear_table(ctx);
    /* The controller reset dropped whatever was still queued: it can no longer
     * be proven to have left the bus, and the counters below start from zero. */
    ctx->inflight_head = 0;
    ctx->inflight_count = 0;
    rx_queue_t *rx_queue = &s_rx_queues[ctx->physical_index];
    rx_queue_t *tx_echo_queue = &s_tx_echo_queues[ctx->physical_index];
    portENTER_CRITICAL(&rx_queue->mux);
    rx_queue->head = 0;
    rx_queue->tail = 0;
    rx_queue->generation++;
    portEXIT_CRITICAL(&rx_queue->mux);
    portENTER_CRITICAL(&tx_echo_queue->mux);
    tx_echo_queue->head = 0;
    tx_echo_queue->tail = 0;
    tx_echo_queue->generation++;
    portEXIT_CRITICAL(&tx_echo_queue->mux);
    portENTER_CRITICAL(&s_state_mux);
    memset(&ctx->stats, 0, sizeof(ctx->stats));
    ctx->cyc_armed_esp32 = 0;
    ctx->cyc_isr_late_max_us = 0;
    ctx->cyc_measure_isr = false;
    ctx->ctrl_fault = false;
    ctx->cyc_suspended = false;
    ctx->cyc_suspend_since_us = 0;
    ctx->cyc_ctrl_check_us = 0;
    portEXIT_CRITICAL(&s_state_mux);
    cyc_due_store(ctx, 0);
    xSemaphoreGive(ctx->cyc_lock);
}

static esp_err_t handle_can_control(uint8_t command, uint8_t channel)
{
    channel_ctx_t *ctx = channel_context(channel);
    if (ctx == NULL) {
        return ESP_ERR_INVALID_ARG;
    }
    if (ctx->can_lock == NULL ||
        xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) != pdTRUE) {
        return ESP_ERR_TIMEOUT;
    }
    if (!channel_ready(ctx)) {
        xSemaphoreGive(ctx->can_lock);
        return ESP_ERR_INVALID_STATE;
    }
    mcp2518fd_t *dev = channel_device(ctx);
    esp_err_t err;
    if (command == CTRL_RESET) {
        invalidate_channel_time(ctx);
        err = mcp2518fd_reset(dev);
        invalidate_channel_time(ctx);
        if (err == ESP_OK) {
            reset_runtime_state(ctx);
        }
    } else if (command == CTRL_BUS_ON) {
        err = mcp2518fd_set_normal(dev);
    } else {
        err = mcp2518fd_set_offline(dev);
        if (err == ESP_OK) {
            disarm_cyclic_deadlines(ctx);
            portENTER_CRITICAL(&s_state_mux);
            ctx->stats.bus_probe_fail = 0;
            ctx->stats.bus_probe_seen = false;
            ctx->stats.bus_fault = false;
            portEXIT_CRITICAL(&s_state_mux);
        }
    }
    xSemaphoreGive(ctx->can_lock);
    return err;
}

static void handle_packet(uint8_t msg_type, uint16_t seq, uint8_t flags,
                          const uint8_t *payload, uint16_t length)
{
    const TickType_t host_tick = xTaskGetTickCount();
    portENTER_CRITICAL(&s_state_mux);
    s_last_host_tick = host_tick;
    portEXIT_CRITICAL(&s_state_mux);
    switch (msg_type) {
    case MSG_HELLO: {
        uint8_t info[4 + sizeof(((esp_app_desc_t *)0)->version)] = {
            1, HELLO_FLAG_RX_SEQ | HELLO_FLAG_TX_ECHO |
                   HELLO_FLAG_DEVICE_INFO, 0, 0};
        const esp_app_desc_t *desc = esp_app_get_description();
        memcpy(info + 4, desc->version, sizeof(desc->version));
        send_packet(MSG_HELLO_ACK, seq, info, sizeof(info));
        break;
    }
    case MSG_TX_FRAME:
        handle_tx_frames(payload, length, seq,
                         (flags & HDR_FLAG_ACK_REQ) != 0);
        break;
    case MSG_CYC_SET:
        handle_cyc_set(payload, length);
        break;
    case MSG_FILTER_SET:
        handle_filter_set(payload, length);
        break;
    case MSG_E2E_SET:
        handle_e2e_set(payload, length);
        break;
    case MSG_CFG_SET:
        handle_cfg_set(payload, length, seq);
        break;
    case MSG_CFG_GET:
        handle_cfg_get(payload, length, seq);
        break;
    case MSG_GET_DEVICE_INFO:
        send_device_info(seq);
        break;
    case MSG_CFG_CALIBRATE:
        handle_calibrate(payload, length, seq);
        break;
    case MSG_STAT:
        if (length <= 1) {
            send_stat(seq, length == 1 ? payload[0] : 0);
        }
        break;
    case MSG_CTRL: {
        if (length < 1) {
            send_ctrl_ack(seq, 0, 1);
            break;
        }
        const uint8_t command = payload[0];
        esp_err_t err = ESP_ERR_INVALID_ARG;
        if (command == CTRL_BUS_ON || command == CTRL_BUS_OFF ||
            command == CTRL_RESET) {
            if (length >= 4) {
                err = handle_can_control(command, payload[1]);
            }
        } else if (command == CTRL_WIFI_ON) {
            err = wifi_portal_set_enabled(true);
        } else if (command == CTRL_WIFI_OFF) {
            err = wifi_portal_set_enabled(false);
        } else if (command == CTRL_WIFI_POWER) {
            const uint16_t arg = length >= 4
                                     ? (uint16_t)(payload[2] |
                                                  (payload[3] << 8))
                                     : 2;
            err = wifi_portal_set_tx_power((int)arg);
        } else if (command == CTRL_DOWNLOAD) {
            err = ESP_OK;
        }
        if (err != ESP_OK) {
            ESP_LOGW(TAG, "CTRL %u failed: %s", command,
                     esp_err_to_name(err));
        }
        send_ctrl_ack(seq, command, err == ESP_OK ? 0 : 1);
        if (err == ESP_OK && command == CTRL_DOWNLOAD) {
            /* Reboot into the ROM USB-Serial-JTAG download mode so esptool
             * can flash without holding BOOT. */
            if (xTaskCreate(download_mode_task, "bstp-download", 3072, NULL,
                            5, NULL) != pdPASS) {
                ESP_LOGE(TAG, "Could not start download-mode task");
            }
        }
        break;
    }
    default:
        break;
    }
}

static void text_write(const char *text, int length)
{
    if (text == NULL || length <= 0) {
        return;
    }
    if (s_tx_lock != NULL) {
        xSemaphoreTake(s_tx_lock, portMAX_DELAY);
    }
    (void)uart_write_bytes(BSTP_UART, text, (size_t)length);
    /* Mirror the human-readable console to native USB CDC, without splitting
     * a binary packet being sent by either RX task. */
    if (usb_link_connected()) {
        (void)usb_link_write((const uint8_t *)text, (size_t)length);
    }
    if (s_tx_lock != NULL) {
        xSemaphoreGive(s_tx_lock);
    }
}

static void text_command(const char *line)
{
    char reply[1536];
    int length = 0;
    if (strcmp(line, "help") == 0) {
        length = snprintf(reply, sizeof(reply),
            "BusSpy serial console\r\n"
            "  help     - this help\r\n"
            "  stat [0|3] - CAN-FD endpoint status (default 0)\r\n"
            "  devinfo  - model/hardware profile/endpoints\r\n"
            "  reset    - reboot the ESP32\r\n"
            "BSTP binary protocol is active on this UART/USB.\r\n"
            "TDC is configured by the host (Off/Auto/Manual);\r\n"
            "TDC = Transmitter Delay Compensation.\r\n");
    } else if (strcmp(line, "devinfo") == 0) {
        uint8_t mac[6] = {0};
        char serial[13] = {0};
        if (esp_read_mac(mac, ESP_MAC_WIFI_STA) == ESP_OK) {
            snprintf(serial, sizeof(serial), "%02X%02X%02X%02X%02X%02X",
                     mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
        }
        int used = snprintf(reply, sizeof(reply),
            "BusSpy %s\r\n"
            "model=BusSpy CAN-FD\r\n"
            "hardware=%s\r\n"
            "profile=%s\r\n"
            "power_policy=%s\r\n"
            "serial=%s\r\n"
            "endpoints=%u (only present ones are routable)\r\n",
            esp_app_get_description()->version, HW_VERSION, HW_PROFILE,
            POWER_POLICY, serial, (unsigned)ENDPOINT_COUNT);
        for (size_t i = 0; i < ENDPOINT_COUNT && used > 0 &&
               used < (int)sizeof(reply); i++) {
            const int n = snprintf(reply + used,
                sizeof(reply) - (size_t)used,
                "  ep%u %-11s bus=%s present=%u max=%luk/%luk\r\n",
                (unsigned)s_endpoints[i].id, s_endpoints[i].label,
                s_endpoints[i].bus_type == EP_BUS_ETH ? "ETH" : "CAN",
                s_endpoints[i].present ? 1u : 0u,
                (unsigned long)s_endpoints[i].max_arb_kbps,
                (unsigned long)s_endpoints[i].max_data_kbps);
            if (n > 0) {
                used += n;
            }
            if (used >= (int)sizeof(reply)) {
                used = (int)sizeof(reply) - 1;
                break;
            }
        }
        length = used;
    } else if (strcmp(line, "stat") == 0 || strcmp(line, "stat 0") == 0 ||
               strcmp(line, "stat 3") == 0) {
        const uint8_t channel = strcmp(line, "stat 3") == 0 ? 3 : 0;
        channel_ctx_t *ctx = channel_context(channel);
        if (ctx == NULL) {
            length = snprintf(reply, sizeof(reply),
                              "channel=%u present=0\r\n", channel);
        } else {
        channel_stats_t stats;
        portENTER_CRITICAL(&s_state_mux);
        stats = ctx->stats;
        portEXIT_CRITICAL(&s_state_mux);
        uint32_t slots = 0, miss = 0, trec = 0, txq_flush = 0, txq_spin = 0;
        uint32_t txq_dropped = 0, txq_dead = 0;
        bool ready = false, offline = false;
        if (xSemaphoreTake(ctx->can_lock, CAN_CONTROL_WAIT) == pdTRUE) {
            ready = channel_ready(ctx);
            if (ready) {
                mcp2518fd_t *dev = channel_device(ctx);
                trec = mcp2518fd_debug_trec(dev);
                offline = mcp2518fd_is_offline(dev);
                txq_flush = mcp2518fd_txq_flush_count(dev);
                txq_dropped = mcp2518fd_txq_dropped_frames(dev);
                txq_spin = mcp2518fd_txq_spin_count(dev);
                txq_dead = mcp2518fd_txq_last_dead_status(dev);
            }
            xSemaphoreGive(ctx->can_lock);
        }
        xSemaphoreTake(ctx->cyc_lock, portMAX_DELAY);
        for (int i = 0; i < ctx->cyc_scan_limit; i++) {
            if (ctx->cyc[i].used) {
                slots++;
                miss += ctx->cyc[i].miss;
            }
        }
        xSemaphoreGive(ctx->cyc_lock);
        clock_sync_status_t sync;
        clock_sync_get_status(&sync);
        uint32_t proto_reject = 0;
        bool suspended = false, ctrl_fault = false;
        portENTER_CRITICAL(&s_state_mux);
        proto_reject = s_proto_reject;
        suspended = ctx->cyc_suspended;
        ctrl_fault = ctx->ctrl_fault;
        portEXIT_CRITICAL(&s_state_mux);
        const char *state = !ready ? "BUS FAIL" :
                            (offline ? "OFFLINE" :
                             (stats.bus_fault ? "NO ACK" :
                              (!stats.bus_probe_seen || stats.bus_probe_fail != 0
                                   ? "WAIT BUS" : "READY")));
        length = snprintf(reply, sizeof(reply),
            "BusSpy %s\r\n"
            "channel=%u state=%s host=%s\r\n"
            "uptime=%lld us\r\n"
            "rx=%lu tx=%lu fail=%lu\r\n"
            "cyc_slots=%lu cyc_miss=%lu cyc_drop=%lu cyc_defer=%lu p99=%lu us\r\n"
            "cyc_prof pass=%lu sleep=%lu work=%lu us wait=%lu us send=%lu us\r\n"
            "cyc_prof2 scan=%lu us lock=%lu us echo=%lu us commit=%lu us txq_flush=%lu txq_spin=%lu\r\n"
            "cyc_max late=%lu us lock=%lu us wait=%lu us send=%lu us echo=%lu us commit=%lu us isr=%lu us\r\n"
            "cyc_guard reject=%lu e2e_skip=%lu proto_reject=%lu txq_dropped=%lu suspended=%d ctrl_fault=%d suspend=%lu ms count=%lu\r\n"
            "cyc_suspend bus=%lu ctrl=%lu probe_ok=%lu bad=%lu skip=%lu timeout=%lu last_err=%lu txq_dead=0x%04lx\r\n"
            "TEC=%lu REC=%lu\r\n"
            "clock_valid=%d master_offset=%lld us drift=%ld ppm clko=%lu Hz\r\n"
            "oled pages=%u flush=%lu us\r\n",
            esp_app_get_description()->version, channel, state,
            bstp_link_host_connected() ? "UP" : "DOWN",
            (long long)esp_timer_get_time(),
            (unsigned long)stats.rx_frames, (unsigned long)stats.tx_frames,
            (unsigned long)stats.tx_fail, (unsigned long)slots,
            (unsigned long)miss, (unsigned long)stats.cyc_drop,
            (unsigned long)stats.cyc_defer, (unsigned long)jitter_p99(&stats),
            (unsigned long)stats.cyc_pass_count,
            (unsigned long)stats.cyc_sleep_count,
            (unsigned long)stats.cyc_work_us,
            (unsigned long)stats.cyc_wait_us,
            (unsigned long)stats.cyc_send_us,
            (unsigned long)stats.cyc_scan_us,
            (unsigned long)stats.cyc_lock_us,
            (unsigned long)stats.cyc_echo_us,
            (unsigned long)stats.cyc_commit_us,
            (unsigned long)txq_flush,
            (unsigned long)txq_spin,
            (unsigned long)stats.cyc_late_max_us,
            (unsigned long)stats.cyc_lock_max_us,
            (unsigned long)stats.cyc_wait_max_us,
            (unsigned long)stats.cyc_send_max_us,
            (unsigned long)stats.cyc_echo_max_us,
            (unsigned long)stats.cyc_commit_max_us,
            (unsigned long)ctx->cyc_isr_late_max_us,
            (unsigned long)stats.cyc_reject, (unsigned long)stats.cyc_e2e_skip,
            (unsigned long)proto_reject,
            (unsigned long)txq_dropped, (int)suspended, (int)ctrl_fault,
            (unsigned long)(stats.cyc_suspend_us / 1000u),
            (unsigned long)stats.cyc_suspend_count,
            (unsigned long)stats.cyc_suspend_bus_count,
            (unsigned long)stats.cyc_suspend_ctrl_count,
            (unsigned long)stats.bus_probe_ok,
            (unsigned long)stats.bus_probe_bad,
            (unsigned long)stats.bus_probe_skip,
            (unsigned long)stats.bus_probe_timeout,
            (unsigned long)stats.bus_probe_last_err,
            (unsigned long)txq_dead,
            (unsigned long)((trec >> 8) & 0xFF),
            (unsigned long)(trec & 0xFF),
            (int)(ready && clock_sync_channel_valid(ctx->physical_index)),
            (long long)sync.offset_us, (long)sync.drift_ppm,
            (unsigned long)clock_ref_hz(),
            (unsigned int)oled_last_pages(),
            (unsigned long)oled_last_flush_us());
        }
    } else if (strcmp(line, "reset") == 0) {
        length = snprintf(reply, sizeof(reply), "resetting...\r\n");
        text_write(reply, length);
        vTaskDelay(pdMS_TO_TICKS(50));
        esp_restart();
        return;
    } else {
        length = snprintf(reply, sizeof(reply),
                          "unknown command '%s'; type help\r\n", line);
    }
    if (length > 0) {
        if (length > (int)sizeof(reply)) length = (int)sizeof(reply);
        text_write(reply, length);
    }
}

static bool process_text_line(void)
{
    if (s_rx_len >= 4 && memcmp(s_rx_buf, "BSTP", 4) == 0) {
        return false;
    }
    size_t end = 0;
    while (end < s_rx_len && s_rx_buf[end] != '\r' &&
           s_rx_buf[end] != '\n') {
        end++;
    }
    if (end == s_rx_len) {
        return false;
    }
    char line[48];
    size_t copy = end < sizeof(line) - 1 ? end : sizeof(line) - 1;
    memcpy(line, s_rx_buf, copy);
    line[copy] = '\0';
    while (copy > 0 && (line[copy - 1] == ' ' || line[copy - 1] == '\t')) {
        line[--copy] = '\0';
    }
    size_t skip = end;
    while (skip < s_rx_len &&
           (s_rx_buf[skip] == '\r' || s_rx_buf[skip] == '\n')) {
        skip++;
    }
    memmove(s_rx_buf, s_rx_buf + skip, s_rx_len - skip);
    s_rx_len -= skip;
    text_command(line);
    return true;
}

static void bstp_task(void *arg)
{
    (void)arg;
    uint8_t chunk[256];
    uint32_t last_logged_dropped = 0;
    while (true) {
        uint32_t dropped = 0;
        if (usb_rx_gap_take(&dropped)) {
            /* The stream lost bytes mid-flight: leftover is an incomplete frame
             * at best, so restart framing from the next bytes. */
            s_rx_len = 0;
            usb_rx_gap_report(dropped, &last_logged_dropped);
        }
        const int got = uart_read_bytes(BSTP_UART, chunk, sizeof(chunk), 0);
        if (got > 0) {
            if (s_rx_len + (size_t)got > sizeof(s_rx_buf)) {
                s_rx_len = 0;
            }
            memcpy(&s_rx_buf[s_rx_len], chunk, (size_t)got);
            s_rx_len += (size_t)got;
        }

        uint8_t usb_chunk[256];
        const size_t usb_got = s_usb_stream != NULL
            ? xStreamBufferReceive(s_usb_stream, usb_chunk,
                                   sizeof(usb_chunk), got > 0 ? 0 : 5)
            : 0;
        if (usb_got > 0) {
            dropped = 0;
            if (usb_rx_gap_take(&dropped)) {
                s_rx_len = 0;
                usb_rx_gap_report(dropped, &last_logged_dropped);
                continue;
            }
            if (s_rx_len + usb_got > sizeof(s_rx_buf)) {
                s_rx_len = 0;
            }
            memcpy(&s_rx_buf[s_rx_len], usb_chunk, usb_got);
            s_rx_len += usb_got;
        }

        while (process_text_line()) {
            /* Consume one UART/USB text command at a time. */
        }

        size_t consumed = 0;
        while (s_rx_len - consumed >= sizeof(bstp_header_t)) {
            const uint8_t *p = &s_rx_buf[consumed];
            if (p[0] != 0x42 || p[1] != 0x53 ||
                p[2] != 0x54 || p[3] != 0x50) {
                consumed++;
                continue;
            }
            bstp_header_t header;
            memcpy(&header, p, sizeof(header));
            if (header.version != BSTP_VERSION ||
                header.payload_len > BSTP_MAX_PAYLOAD) {
                note_proto_reject(header.version != BSTP_VERSION
                                      ? "unsupported version"
                                      : "payload over BSTP_MAX_PAYLOAD",
                                  header.payload_len);
                /* Skip the whole header instead of resynchronizing byte by
                 * byte: an over-limit length means the stream is already out
                 * of step and must not be scanned one magic check at a time. */
                consumed += sizeof(header);
                continue;
            }
            const size_t total = sizeof(header) + header.payload_len;
            if (s_rx_len - consumed < total) {
                break;
            }
            handle_packet(header.msg_type, header.seq, header.flags,
                          p + sizeof(header), header.payload_len);
            consumed += total;
        }
        if (consumed > 0) {
            memmove(s_rx_buf, &s_rx_buf[consumed], s_rx_len - consumed);
            s_rx_len -= consumed;
        }
    }
}

esp_err_t bstp_link_start(void)
{
    const uart_config_t config = {
        .baud_rate = BSTP_BAUD,
        .data_bits = UART_DATA_8_BITS,
        .parity = UART_PARITY_DISABLE,
        .stop_bits = UART_STOP_BITS_1,
        .flow_ctrl = UART_HW_FLOWCTRL_DISABLE,
        .source_clk = UART_SCLK_DEFAULT,
    };

    if (!uart_is_driver_installed(BSTP_UART)) {
        esp_err_t err = uart_driver_install(BSTP_UART, 4096, 0, 0, NULL, 0);
        if (err != ESP_OK && err != ESP_ERR_INVALID_STATE) {
            ESP_LOGE(TAG, "UART driver install failed: %s",
                     esp_err_to_name(err));
            return err;
        }
    }
    ESP_RETURN_ON_ERROR(uart_param_config(BSTP_UART, &config), TAG,
                        "UART param config failed");
    ESP_RETURN_ON_ERROR(uart_set_pin(BSTP_UART, 43, 44,
                                     UART_PIN_NO_CHANGE,
                                     UART_PIN_NO_CHANGE), TAG,
                        "UART pin config failed");

    s_tx_lock = xSemaphoreCreateMutex();
    s_usb_stream = xStreamBufferCreate(2048, 1);
    if (s_tx_lock == NULL || s_usb_stream == NULL) {
        return ESP_ERR_NO_MEM;
    }
    for (size_t i = 0; i < CAN_CHANNEL_COUNT; i++) {
        channel_ctx_t *ctx = &s_channels[i];
        ctx->can_lock = xSemaphoreCreateMutex();
        ctx->cyc_lock = xSemaphoreCreateMutex();
        if (ctx->can_lock == NULL || ctx->cyc_lock == NULL) {
            return ESP_ERR_NO_MEM;
        }
    }
    for (size_t i = 0; i < CAN_CHANNEL_COUNT; i++) {
        rx_queue_t *queues[] = {&s_rx_queues[i], &s_tx_echo_queues[i]};
        const size_t queue_bytes[] = {RX_QUEUE_BYTES, TX_ECHO_QUEUE_BYTES};
        for (size_t q = 0; q < 2; q++) {
            rx_queue_t *queue = queues[q];
            queue->capacity = queue_bytes[q] / sizeof(rx_queue_entry_t);
            queue->producer_lock = xSemaphoreCreateMutex();
            if (queue->producer_lock == NULL) {
                return ESP_ERR_NO_MEM;
            }
            queue->entries = heap_caps_malloc(queue_bytes[q],
                                              MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
            if (queue->entries == NULL) {
                ESP_LOGE(TAG, "PSRAM %s queue allocation failed: %u bytes",
                         q == 0 ? "RX" : "TX echo", (unsigned)queue_bytes[q]);
                return ESP_ERR_NO_MEM;
            }
            ESP_LOGI(TAG, "CAN ep%u host %s queue: %u frames in PSRAM",
                     s_channels[i].channel, q == 0 ? "RX" : "TX echo",
                     (unsigned)queue->capacity);
        }
    }
    /* bstp sits at the RX priority, below the cyclic tasks: at priority 9 it
     * preempted whichever cyclic task shared its core and pushed that channel's
     * slots past their deadlines. */
    if (xTaskCreate(bstp_task, "bstp", 6144, NULL, 7, NULL) != pdPASS ||
        xTaskCreate(rx_drain_task, "rx-drain", 6144, NULL, 6, NULL) != pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    for (size_t i = 0; i < CAN_CHANNEL_COUNT; i++) {
        channel_ctx_t *ctx = &s_channels[i];
        /* Queued frames are held in the channel context, not on this stack. */
        if (xTaskCreatePinnedToCore(cyc_task, i == 0 ? "cyc-can1" : "cyc-can2",
                                    6144, ctx, 8, NULL, i == 0 ? 0 : 1) != pdPASS ||
            xTaskCreatePinnedToCore(can_rx_task, i == 0 ? "rx-can1" : "rx-can2",
                                    4096, ctx, 7, NULL, i == 0 ? 0 : 1) != pdPASS) {
            return ESP_ERR_NO_MEM;
        }
    }
    ESP_LOGI(TAG, "BSTP %s over UART0 at %d baud", HW_PROFILE, BSTP_BAUD);
    return ESP_OK;
}

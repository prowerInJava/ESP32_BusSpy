#include "clock_sync.h"

#include "clock_ref.h"

#include <stddef.h>

#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "mcp2518fd.h"

static const char *TAG = "clock_sync";

static portMUX_TYPE s_lock = portMUX_INITIALIZER_UNLOCKED;
static bool s_valid;
static uint32_t s_samples;
static uint64_t s_ref_mcp_us;
static int64_t s_ref_esp_us;
static double s_mcp_per_esp = 1.0;   /* MCP ticks per ESP tick */
static int64_t s_offset_us;

void clock_sync_reset(void)
{
    taskENTER_CRITICAL(&s_lock);
    s_valid = false;
    s_samples = 0;
    s_ref_mcp_us = 0;
    s_ref_esp_us = 0;
    s_mcp_per_esp = 1.0;
    s_offset_us = 0;
    taskEXIT_CRITICAL(&s_lock);
}

bool clock_sync_sample(void)
{
    if (!mcp2518fd_is_ready()) {
        return false;
    }

    /* Read the TBC and bracket it with the ESP timer; the midpoint removes
     * most of the SPI transaction latency from the offset estimate. */
    const int64_t esp_before = esp_timer_get_time();
    const uint64_t mcp = mcp2518fd_timestamp_us64();
    const int64_t esp_after = esp_timer_get_time();
    if (mcp == 0) {
        return false;
    }
    const int64_t esp = (esp_before + esp_after) / 2;

    taskENTER_CRITICAL(&s_lock);
    if (!s_valid) {
        s_ref_mcp_us = mcp;
        s_ref_esp_us = esp;
        s_offset_us = (int64_t)mcp - esp;
        s_samples = 1;
        s_valid = true;
        taskEXIT_CRITICAL(&s_lock);
        ESP_LOGI(TAG, "initial offset=%lld us", (long long)s_offset_us);
        return true;
    }

    const int64_t dmcp = (int64_t)(mcp - s_ref_mcp_us);
    const int64_t desp = esp - s_ref_esp_us;
    if (dmcp < 0 || desp <= 0) {
        /* TBC wrap/reset or a non-monotonic ESP sample: rebase only. */
        s_ref_mcp_us = mcp;
        s_ref_esp_us = esp;
        s_offset_us = (int64_t)mcp - esp;
        taskEXIT_CRITICAL(&s_lock);
        return false;
    }

    if (desp >= 100000) {  /* at least 100 ms of separation */
        const double ratio = (double)dmcp / (double)desp;
        if (ratio > 0.98 && ratio < 1.02) {
            /* EWMA keeps the estimate stable without hiding real drift. */
            s_mcp_per_esp = s_mcp_per_esp * 0.95 + ratio * 0.05;
        }
    }
    s_ref_mcp_us = mcp;
    s_ref_esp_us = esp;
    s_offset_us = (int64_t)mcp - esp;
    s_samples++;
    const uint32_t samples = s_samples;
    const int64_t offset = s_offset_us;
    const double scale = s_mcp_per_esp;
    taskEXIT_CRITICAL(&s_lock);
    if ((samples % 20u) == 0u) {
        ESP_LOGI(TAG,
                 "samples=%lu mcp=%llu esp=%lld offset=%lld us "
                 "drift=%d ppm clko=%lu Hz",
                 (unsigned long)samples, (unsigned long long)mcp,
                 (long long)esp, (long long)offset,
                 (int)((scale - 1.0) * 1000000.0),
                 (unsigned long)clock_ref_hz());
    }
    return true;
}

int64_t clock_sync_esp_to_mcp(int64_t esp_us)
{
    taskENTER_CRITICAL(&s_lock);
    const int64_t out = (int64_t)s_ref_mcp_us +
                        (int64_t)((esp_us - s_ref_esp_us) * s_mcp_per_esp);
    taskEXIT_CRITICAL(&s_lock);
    return out;
}

int64_t clock_sync_mcp_to_esp(uint64_t mcp_us)
{
    taskENTER_CRITICAL(&s_lock);
    const double scale = s_mcp_per_esp > 0.0 ? s_mcp_per_esp : 1.0;
    const int64_t out = s_ref_esp_us +
                        (int64_t)(((int64_t)(mcp_us - s_ref_mcp_us)) / scale);
    taskEXIT_CRITICAL(&s_lock);
    return out;
}

void clock_sync_get_status(clock_sync_status_t *out)
{
    if (out == NULL) {
        return;
    }
    taskENTER_CRITICAL(&s_lock);
    out->valid = s_valid;
    out->samples = s_samples;
    out->offset_us = s_offset_us;
    out->drift_ppm = (int32_t)((s_mcp_per_esp - 1.0) * 1000000.0);
    taskEXIT_CRITICAL(&s_lock);
}

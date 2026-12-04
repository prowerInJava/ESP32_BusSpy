#pragma once

#include <stdbool.h>
#include <stdint.h>

typedef struct {
    bool valid;
    uint32_t samples;
    int64_t offset_us;       /* MCP TBC - ESP timer at the last sample */
    int32_t drift_ppm;       /* MCP clock minus ESP clock, parts per million */
} clock_sync_status_t;

/* Feed one MCP-TBC / ESP-timer pair. Safe to call from the status task. */
bool clock_sync_sample(void);

/* Convert between the two clocks using the latest calibration. */
int64_t clock_sync_esp_to_mcp(int64_t esp_us);
int64_t clock_sync_mcp_to_esp(uint64_t mcp_us);

void clock_sync_get_status(clock_sync_status_t *out);
void clock_sync_reset(void);

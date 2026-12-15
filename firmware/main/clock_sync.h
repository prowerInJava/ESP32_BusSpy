#pragma once

#include <stdbool.h>
#include <stdint.h>

typedef struct {
    bool valid;
    uint32_t samples;
    int64_t offset_us;       /* MCP TBC - ESP timer at the last sample */
    int32_t drift_ppm;       /* MCP clock minus ESP clock, parts per million */
} clock_sync_status_t;

/* Sample both controller clocks against ESP timer midpoints. */
bool clock_sync_sample(void);

/* Convert between the two clocks using the latest calibration. */
int64_t clock_sync_esp_to_mcp(int64_t esp_us);
int64_t clock_sync_mcp_to_esp(uint64_t mcp_us);

void clock_sync_get_status(clock_sync_status_t *out);
void clock_sync_reset(void);
void clock_sync_invalidate(unsigned index);
bool clock_sync_channel_valid(unsigned index);
uint32_t clock_sync_master_generation(void);
/* Reject frames captured before the controller's latest TBC reset. */
uint64_t clock_sync_local_to_master(unsigned index, uint64_t local_us,
                                    uint32_t timestamp_generation);

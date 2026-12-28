#include "clock_sync.h"

#include <stddef.h>

#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "mcp2518fd.h"

#define SYNC_MAX_AGE_US 3000000
#define SYNC_MAX_READ_US 2000

static portMUX_TYPE s_lock = portMUX_INITIALIZER_UNLOCKED;

typedef struct {
    bool valid;
    uint32_t samples;
    uint32_t generation;
    uint32_t timestamp_generation;
    uint64_t local_ref;
    int64_t master_ref;
    int64_t sampled_at;
    double master_per_local;
} clock_mapping_t;

static clock_mapping_t s_master = {.master_per_local = 1.0};
static clock_mapping_t s_follower = {.master_per_local = 1.0};

static bool fresh(const clock_mapping_t *map, int64_t now)
{
    return map->valid && now - map->sampled_at <= SYNC_MAX_AGE_US;
}

static int64_t mapped(const clock_mapping_t *map, uint64_t local)
{
    return map->master_ref +
           (int64_t)(((int64_t)local - (int64_t)map->local_ref) *
                     map->master_per_local);
}

static void invalidate(clock_mapping_t *map)
{
    map->valid = false;
    map->samples = 0;
    map->master_per_local = 1.0;
    map->generation++;
}

void clock_sync_invalidate(unsigned index)
{
    taskENTER_CRITICAL(&s_lock);
    if (index == 0) {
        invalidate(&s_master);
        invalidate(&s_follower);
    } else if (index == 1) {
        invalidate(&s_follower);
    }
    taskEXIT_CRITICAL(&s_lock);
}

void clock_sync_reset(void)
{
    clock_sync_invalidate(0);
}

static bool read_sample(unsigned index, uint64_t *tbc, int64_t *midpoint,
                        uint32_t *generation)
{
    mcp2518fd_t *dev = mcp2518fd_get(index);
    if (!mcp2518fd_is_ready(dev)) {
        return false;
    }
    const int64_t before = esp_timer_get_time();
    const esp_err_t err = mcp2518fd_read_timestamp(dev, tbc, generation);
    const int64_t after = esp_timer_get_time();
    *midpoint = before + (after - before) / 2;
    return err == ESP_OK && *tbc != 0 && after - before <= SYNC_MAX_READ_US;
}

static void update(clock_mapping_t *map, uint64_t local, int64_t master,
                   int64_t sampled_at, uint32_t timestamp_generation)
{
    if (!fresh(map, sampled_at) || local < map->local_ref ||
        master < map->master_ref ||
        map->timestamp_generation != timestamp_generation) {
        invalidate(map);
    }
    if (map->valid) {
        const int64_t delta_local = (int64_t)local - (int64_t)map->local_ref;
        const int64_t delta_master = master - map->master_ref;
        if (delta_local >= 100000 && delta_master > 0) {
            const double ratio = (double)delta_master / (double)delta_local;
            if (ratio > 0.98 && ratio < 1.02) {
                map->master_per_local = map->master_per_local * 0.95 + ratio * 0.05;
            }
        }
    }
    map->local_ref = local;
    map->master_ref = master;
    map->sampled_at = sampled_at;
    map->timestamp_generation = timestamp_generation;
    map->samples++;
    map->valid = true;
}

bool clock_sync_sample(void)
{
    uint32_t master_generation;
    uint32_t follower_generation;
    taskENTER_CRITICAL(&s_lock);
    master_generation = s_master.generation;
    follower_generation = s_follower.generation;
    taskEXIT_CRITICAL(&s_lock);

    uint64_t master_tbc = 0, follower_tbc = 0;
    uint32_t master_epoch = 0, follower_epoch = 0;
    int64_t master_mid = 0, follower_mid = 0;
    if (!read_sample(0, &master_tbc, &master_mid, &master_epoch)) {
        return false;
    }
#if MCP2518FD_COUNT > 1
    const bool follower_ok = read_sample(1, &follower_tbc, &follower_mid,
                                         &follower_epoch);
#else
    const bool follower_ok = false;
#endif

    taskENTER_CRITICAL(&s_lock);
    if (master_generation != s_master.generation) {
        taskEXIT_CRITICAL(&s_lock);
        return false;
    }
    const bool follower_unchanged = follower_generation == s_follower.generation;
    if (!fresh(&s_master, master_mid) ||
        (int64_t)master_tbc < s_master.master_ref ||
        master_epoch != s_master.timestamp_generation) {
        invalidate(&s_follower);
    }
    update(&s_master, (uint64_t)master_mid, (int64_t)master_tbc, master_mid,
           master_epoch);
    if (follower_ok && follower_unchanged) {
        // Align the two SPI read midpoints before fitting CAN2 directly to CAN1.
        const int64_t aligned_master = (int64_t)master_tbc +
            (int64_t)((follower_mid - master_mid) * s_master.master_per_local);
        update(&s_follower, follower_tbc, aligned_master, follower_mid,
               follower_epoch);
    }
    taskEXIT_CRITICAL(&s_lock);
    return true;
}

bool clock_sync_channel_valid(unsigned index)
{
    const int64_t now = esp_timer_get_time();
    taskENTER_CRITICAL(&s_lock);
    const bool valid = index < MCP2518FD_COUNT && fresh(&s_master, now) &&
                       (index == 0 || fresh(&s_follower, now));
    taskEXIT_CRITICAL(&s_lock);
    return valid;
}

uint32_t clock_sync_master_generation(void)
{
    const int64_t now = esp_timer_get_time();
    taskENTER_CRITICAL(&s_lock);
    const uint32_t generation = fresh(&s_master, now)
                                    ? s_master.timestamp_generation : 0;
    taskEXIT_CRITICAL(&s_lock);
    return generation;
}

uint64_t clock_sync_local_to_master(unsigned index, uint64_t local_us,
                                    uint32_t timestamp_generation)
{
    const int64_t now = esp_timer_get_time();
    taskENTER_CRITICAL(&s_lock);
    int64_t out = 0;
    if (local_us != 0 && fresh(&s_master, now)) {
        if (index == 0 && timestamp_generation == s_master.timestamp_generation) {
            out = (int64_t)local_us;
        } else if (index == 1 && fresh(&s_follower, now) &&
                   timestamp_generation == s_follower.timestamp_generation) {
            out = mapped(&s_follower, local_us);
        }
    }
    taskEXIT_CRITICAL(&s_lock);
    return out > 0 ? (uint64_t)out : 0;
}

int64_t clock_sync_esp_to_mcp(int64_t esp_us)
{
    const int64_t now = esp_timer_get_time();
    taskENTER_CRITICAL(&s_lock);
    const int64_t out = fresh(&s_master, now)
                            ? mapped(&s_master, (uint64_t)esp_us) : 0;
    taskEXIT_CRITICAL(&s_lock);
    return out > 0 ? out : 0;
}

int64_t clock_sync_mcp_to_esp(uint64_t mcp_us)
{
    const int64_t now = esp_timer_get_time();
    taskENTER_CRITICAL(&s_lock);
    const int64_t out = fresh(&s_master, now)
        ? (int64_t)s_master.local_ref +
          (int64_t)(((int64_t)mcp_us - s_master.master_ref) /
                    s_master.master_per_local) : 0;
    taskEXIT_CRITICAL(&s_lock);
    return out > 0 ? out : 0;
}

bool clock_sync_snapshot(unsigned index, clock_sync_map_t *out)
{
    if (out == NULL) {
        return false;
    }
    const int64_t now = esp_timer_get_time();
    taskENTER_CRITICAL(&s_lock);
    const clock_mapping_t *map = index == 0 ? &s_master : &s_follower;
    out->valid = index < MCP2518FD_COUNT && fresh(&s_master, now) &&
                 (index == 0 || fresh(&s_follower, now));
    out->local_ref = map->local_ref;
    out->master_ref = map->master_ref;
    out->esp_ref = map->sampled_at;
    out->master_per_local = map->master_per_local;
    taskEXIT_CRITICAL(&s_lock);
    return out->valid;
}

int64_t clock_sync_map_esp_to_mcp(const clock_sync_map_t *map, int64_t esp_us)
{
    if (map == NULL || !map->valid || esp_us <= 0) {
        return 0;
    }
    const int64_t out = map->master_ref +
        (int64_t)(((int64_t)esp_us - map->esp_ref) * map->master_per_local);
    return out > 0 ? out : 0;
}

int64_t clock_sync_map_mcp_to_esp(const clock_sync_map_t *map, uint64_t mcp_us)
{
    if (map == NULL || !map->valid || mcp_us == 0) {
        return 0;
    }
    const int64_t out = map->esp_ref +
        (int64_t)(((int64_t)mcp_us - map->master_ref) / map->master_per_local);
    return out > 0 ? out : 0;
}

void clock_sync_get_status(clock_sync_status_t *out)
{
    if (out == NULL) {
        return;
    }
    const int64_t now = esp_timer_get_time();
    taskENTER_CRITICAL(&s_lock);
    out->valid = fresh(&s_master, now);
    out->samples = s_master.samples;
    out->offset_us = s_master.master_ref - (int64_t)s_master.local_ref;
    out->drift_ppm = (int32_t)((s_master.master_per_local - 1.0) * 1000000.0);
    taskEXIT_CRITICAL(&s_lock);
}

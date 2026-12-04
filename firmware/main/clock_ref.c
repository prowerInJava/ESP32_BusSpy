#include "clock_ref.h"

#include <stdbool.h>

#include "board.h"
#include "driver/pulse_cnt.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

static const char *TAG = "clock_ref";
static pcnt_unit_handle_t s_unit;
static volatile uint32_t s_hz;
static volatile uint32_t s_edges;

static void clock_ref_task(void *arg)
{
    (void)arg;
    uint64_t window_edges = 0;
    int64_t window_start = esp_timer_get_time();
    while (true) {
        int count = 0;
        if (s_unit != NULL &&
            pcnt_unit_get_count(s_unit, &count) == ESP_OK) {
            if (count > 0) {
                window_edges += (uint32_t)count;
                s_edges += (uint32_t)count;
            }
            (void)pcnt_unit_clear_count(s_unit);
        }
        const int64_t now = esp_timer_get_time();
        const int64_t elapsed = now - window_start;
        if (elapsed >= 1000000) {
            s_hz = (uint32_t)((window_edges * 1000000ULL) /
                              (uint64_t)elapsed);
            window_edges = 0;
            window_start = now;
        }
        vTaskDelay(pdMS_TO_TICKS(2));
    }
}

esp_err_t clock_ref_start(void)
{
    if (s_unit != NULL) {
        return ESP_OK;
    }
    const pcnt_unit_config_t unit_config = {
        .low_limit = -1,
        .high_limit = 32700,
        .flags.accum_count = 1,
    };
    esp_err_t err = pcnt_new_unit(&unit_config, &s_unit);
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "PCNT unit unavailable: %s", esp_err_to_name(err));
        return err;
    }
    const pcnt_chan_config_t channel_config = {
        .edge_gpio_num = BOARD_CAN1_CLKO_GPIO,
        .level_gpio_num = -1,
    };
    pcnt_channel_handle_t channel = NULL;
    err = pcnt_new_channel(s_unit, &channel_config, &channel);
    if (err != ESP_OK) {
        ESP_LOGW(TAG, "PCNT channel failed: %s", esp_err_to_name(err));
        pcnt_del_unit(s_unit);
        s_unit = NULL;
        return err;
    }
    (void)pcnt_channel_set_edge_action(
        channel, PCNT_CHANNEL_EDGE_ACTION_INCREASE,
        PCNT_CHANNEL_EDGE_ACTION_HOLD);
    (void)pcnt_unit_enable(s_unit);
    (void)pcnt_unit_clear_count(s_unit);
    (void)pcnt_unit_start(s_unit);
    if (xTaskCreate(clock_ref_task, "clock_ref", 3072, NULL, 2, NULL) !=
        pdPASS) {
        return ESP_ERR_NO_MEM;
    }
    ESP_LOGI(TAG, "CLKO monitor on GPIO%d", BOARD_CAN1_CLKO_GPIO);
    return ESP_OK;
}

uint32_t clock_ref_hz(void)
{
    return s_hz;
}

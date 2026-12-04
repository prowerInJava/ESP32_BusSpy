/*
 * ESP32-S3 N16R8 board diagnostic: PSRAM check + header pin probe.
 *
 * The probe configures safe header GPIOs as inputs with internal pull-ups.
 * Touch a header pin to GND with a jumper wire; the serial log prints which
 * GPIO went low. This maps header positions to GPIO numbers without a
 * multimeter.
 *
 * Strapping pins (0/3/45/46), native USB (19/20), Octal PSRAM (26-37),
 * UART0 (43/44), JTAG (39-42) and the RGB LED (48) are deliberately excluded.
 */

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

#include "driver/gpio.h"
#include "esp_err.h"
#include "esp_log.h"
#include "esp_psram.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

static const char *TAG = "gpio_scan";

static const gpio_num_t s_probe_pins[] = {
    GPIO_NUM_1,  GPIO_NUM_2,  GPIO_NUM_4,  GPIO_NUM_5,  GPIO_NUM_6,
    GPIO_NUM_7,  GPIO_NUM_8,  GPIO_NUM_9,  GPIO_NUM_10, GPIO_NUM_11,
    GPIO_NUM_12, GPIO_NUM_13, GPIO_NUM_14, GPIO_NUM_15, GPIO_NUM_16,
    GPIO_NUM_17, GPIO_NUM_18, GPIO_NUM_21, GPIO_NUM_38, GPIO_NUM_47,
};
#define PIN_COUNT (sizeof(s_probe_pins) / sizeof(s_probe_pins[0]))

static int s_last[PIN_COUNT];

static void check_psram(void)
{
    if (!esp_psram_is_initialized()) {
        ESP_LOGE(TAG, "Octal PSRAM did not initialize");
        return;
    }
    const size_t size = esp_psram_get_size();
    ESP_LOGI(TAG, "PSRAM initialized: %u MB",
             (unsigned)(size / (1024U * 1024U)));
    if (size != 8U * 1024U * 1024U) {
        ESP_LOGW(TAG, "Expected 8 MB; detected %u bytes", (unsigned)size);
    }
}

void app_main(void)
{
    check_psram();

    gpio_config_t config = {
        .pin_bit_mask = 0,
        .mode = GPIO_MODE_INPUT,
        .pull_up_en = GPIO_PULLUP_ENABLE,
        .pull_down_en = GPIO_PULLDOWN_DISABLE,
        .intr_type = GPIO_INTR_DISABLE,
    };
    for (size_t i = 0; i < PIN_COUNT; i++) {
        if (!GPIO_IS_VALID_GPIO(s_probe_pins[i])) {
            ESP_LOGW(TAG, "GPIO%d is invalid; skipped", s_probe_pins[i]);
            continue;
        }
        config.pin_bit_mask |= 1ULL << s_probe_pins[i];
    }
    ESP_ERROR_CHECK(gpio_config(&config));
    vTaskDelay(pdMS_TO_TICKS(100));

    ESP_LOGI(TAG, "===== HEADER PIN PROBE =====");
    ESP_LOGI(TAG, "All safe GPIOs are inputs with internal pull-ups.");
    ESP_LOGI(TAG, "Touch a header pin to GND; the log prints its GPIO number.");
    ESP_LOGI(TAG, "Never touch 3V3/5V. Disconnect OLED/MCP before probing.");

    for (size_t i = 0; i < PIN_COUNT; i++) {
        s_last[i] = gpio_get_level(s_probe_pins[i]);
        ESP_LOGI(TAG, "GPIO%-2d initial=%d", s_probe_pins[i], s_last[i]);
    }

    for (;;) {
        for (size_t i = 0; i < PIN_COUNT; i++) {
            const int level = gpio_get_level(s_probe_pins[i]);
            if (level != s_last[i]) {
                ESP_LOGI(TAG, "GPIO%-2d -> %s", s_probe_pins[i],
                         level ? "HIGH (released)" : "LOW (touched to GND)");
                s_last[i] = level;
            }
        }
        vTaskDelay(pdMS_TO_TICKS(15));
    }
}

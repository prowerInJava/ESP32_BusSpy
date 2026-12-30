#include "rgb_status.h"

#include "board.h"
#include "driver/rmt_tx.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "led_strip.h"
#include "nvs.h"

#define RGB_LED_COUNT 1
#define RGB_LED_RMT_RESOLUTION_HZ 10000000
#define RGB_NVS_NAMESPACE "busspy_rgb"
#define RGB_DEFAULT_BRIGHTNESS 12
#define RGB_DEFAULT_INTERVAL_MS 1000
#define RGB_MIN_BRIGHTNESS 1
#define RGB_MIN_INTERVAL_MS 100
#define RGB_MAX_INTERVAL_MS 10000

typedef struct {
    uint8_t red;
    uint8_t green;
    uint8_t blue;
} rgb_color_t;

typedef struct {
    bool enabled;
    uint8_t brightness;
    uint32_t interval_ms;
    bool ready;
    bool fault;
    bool no_ack;
    bool wait_bus;
    bool all_offline;
    int64_t last_rx_us;
    int64_t last_tx_us;
} rgb_state_t;

static const char *TAG = "rgb_status";
static led_strip_handle_t s_led_strip;
static TaskHandle_t s_led_task;
static bool s_led_ready;
static volatile bool s_sleeping;
static portMUX_TYPE s_state_lock = portMUX_INITIALIZER_UNLOCKED;
static rgb_state_t s_state = {
    .enabled = true,
    .brightness = RGB_DEFAULT_BRIGHTNESS,
    .interval_ms = RGB_DEFAULT_INTERVAL_MS,
    .fault = true,
};

static esp_err_t load_settings(void)
{
    nvs_handle_t nvs;
    esp_err_t err = nvs_open(RGB_NVS_NAMESPACE, NVS_READONLY, &nvs);
    if (err == ESP_ERR_NVS_NOT_FOUND) {
        return ESP_OK;
    }
    if (err != ESP_OK) {
        return err;
    }

    uint8_t brightness = RGB_DEFAULT_BRIGHTNESS;
    uint8_t enabled = 1;
    uint32_t interval_ms = RGB_DEFAULT_INTERVAL_MS;
    esp_err_t enabled_err = nvs_get_u8(nvs, "enabled", &enabled);
    esp_err_t brightness_err = nvs_get_u8(nvs, "brightness", &brightness);
    esp_err_t interval_err = nvs_get_u32(nvs, "interval", &interval_ms);
    nvs_close(nvs);

    if (enabled_err != ESP_OK && enabled_err != ESP_ERR_NVS_NOT_FOUND) {
        return enabled_err;
    }
    if (brightness_err != ESP_OK && brightness_err != ESP_ERR_NVS_NOT_FOUND) {
        return brightness_err;
    }
    if (interval_err != ESP_OK && interval_err != ESP_ERR_NVS_NOT_FOUND) {
        return interval_err;
    }
    if (enabled > 1) {
        ESP_LOGW(TAG, "Saved RGB enabled flag is invalid; using enabled");
        enabled = 1;
    }
    if (brightness < RGB_MIN_BRIGHTNESS) {
        ESP_LOGW(TAG, "Saved RGB brightness is invalid; using default");
        brightness = RGB_DEFAULT_BRIGHTNESS;
    }
    if (interval_ms < RGB_MIN_INTERVAL_MS ||
        interval_ms > RGB_MAX_INTERVAL_MS) {
        ESP_LOGW(TAG, "Saved RGB interval is invalid; using default");
        interval_ms = RGB_DEFAULT_INTERVAL_MS;
    }

    s_state.enabled = enabled != 0;
    s_state.brightness = brightness;
    s_state.interval_ms = interval_ms;
    return ESP_OK;
}

static void snapshot_state(rgb_state_t *snapshot)
{
    portENTER_CRITICAL(&s_state_lock);
    *snapshot = s_state;
    portEXIT_CRITICAL(&s_state_lock);
}

/*
 * WS2812 priority:
 * 1. disabled/deep sleep: off
 * 2. all channels OFFLINE: off
 * 3. any BUS FAIL/BUS FAULT: red
 * 4. recent RX/TX on any channel: blue/amber, RX only: blue/green, TX only: amber/green
 * 5. idle with any NO ACK: magenta
 * 6. idle with any WAIT BUS: cyan
 * 7. idle ready: green
 */
static rgb_color_t current_color(const rgb_state_t *state, int64_t now_us)
{
    if (!state->enabled) {
        return (rgb_color_t){.red = 0, .green = 0, .blue = 0};
    }
    const uint8_t level = state->brightness;
    const rgb_color_t ready = {.red = 0, .green = level, .blue = 0};
    const rgb_color_t rx = {.red = 0, .green = 0, .blue = level};
    const rgb_color_t tx = {
        .red = level,
        .green = (uint8_t)(level / 4),
        .blue = 0,
    };
    /* 总线探针连续无 ACK（单节点/对端未启动）用洋红色区分于真正的故障红。 */
    const rgb_color_t no_ack = {.red = level, .green = 0, .blue = level};
    const rgb_color_t wait_bus = {.red = 0, .green = level, .blue = level};

    if (state->all_offline) {
        return (rgb_color_t){0};
    }
    if (state->fault || !state->ready) {
        return (rgb_color_t){.red = level, .green = 0, .blue = 0};
    }

    const int64_t interval_us = (int64_t)state->interval_ms * 1000;
    const int64_t active_window_us = interval_us * 2;
    const bool rx_active = state->last_rx_us > 0 &&
                           now_us - state->last_rx_us <= active_window_us;
    const bool tx_active = state->last_tx_us > 0 &&
                           now_us - state->last_tx_us <= active_window_us;
    const bool first_phase = ((now_us / interval_us) & 1) == 0;

    if (rx_active && tx_active) {
        return first_phase ? rx : tx;
    }
    if (rx_active) {
        return first_phase ? rx : ready;
    }
    if (tx_active) {
        return first_phase ? tx : ready;
    }
    if (state->no_ack) {
        return no_ack;
    }
    if (state->wait_bus) {
        return wait_bus;
    }
    return ready;
}

static esp_err_t apply_color(rgb_color_t color)
{
    if (!s_led_ready) {
        return ESP_ERR_INVALID_STATE;
    }
    esp_err_t err = led_strip_set_pixel(
        s_led_strip, 0, color.red, color.green, color.blue);
    if (err == ESP_OK) {
        err = led_strip_refresh(s_led_strip);
    }
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "RGB LED update failed: %s", esp_err_to_name(err));
        s_led_ready = false;
    }
    return err;
}

static esp_err_t run_startup_color_cycle(void)
{
    const uint8_t level = s_state.brightness;
    const rgb_color_t colors[] = {
        {.red = 0, .green = level, .blue = 0},
        {.red = level, .green = 0, .blue = 0},
        {.red = 0, .green = 0, .blue = level},
        {.red = level, .green = (uint8_t)(level / 4), .blue = 0},
    };
    const char *names[] = {"green", "red", "blue", "amber"};

    ESP_LOGI(TAG, "RGB startup self-test: green, red, blue, amber");
    for (size_t i = 0; i < sizeof(colors) / sizeof(colors[0]); i++) {
        const esp_err_t err = apply_color(colors[i]);
        if (err != ESP_OK) {
            return err;
        }
        ESP_LOGI(TAG, "RGB startup self-test: %s", names[i]);
        vTaskDelay(pdMS_TO_TICKS(150));
    }
    return apply_color((rgb_color_t){0});
}

static void rgb_status_task(void *arg)
{
    (void)arg;
    rgb_color_t last_color = {.red = 0xFF, .green = 0xFF, .blue = 0xFF};
    while (true) {
        if (s_sleeping) {
            vTaskSuspend(NULL);
        }
        rgb_state_t state;
        snapshot_state(&state);
        const rgb_color_t color = current_color(&state, esp_timer_get_time());
        if (color.red != last_color.red ||
            color.green != last_color.green ||
            color.blue != last_color.blue) {
            (void)apply_color(color);
            last_color = color;
        }
        if (!state.enabled) {
            ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
            continue;
        }
        ulTaskNotifyTake(pdTRUE, pdMS_TO_TICKS(20));
    }
}

esp_err_t rgb_status_init(void)
{
    const esp_err_t settings_err = load_settings();
    if (settings_err != ESP_OK) {
        ESP_LOGE(TAG, "Could not load RGB settings: %s; using defaults",
                 esp_err_to_name(settings_err));
    }

    const led_strip_config_t strip_config = {
        .strip_gpio_num = BOARD_RGB_LED_GPIO,
        .max_leds = RGB_LED_COUNT,
        .led_model = LED_MODEL_WS2812,
        .color_component_format = LED_STRIP_COLOR_COMPONENT_FMT_GRB,
        .flags.invert_out = false,
    };
    const led_strip_rmt_config_t rmt_config = {
        .clk_src = RMT_CLK_SRC_DEFAULT,
        .resolution_hz = RGB_LED_RMT_RESOLUTION_HZ,
        .flags.with_dma = false,
    };
    esp_err_t err = led_strip_new_rmt_device(
        &strip_config, &rmt_config, &s_led_strip);
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "Could not initialize RGB LED: %s", esp_err_to_name(err));
        return err;
    }
    s_led_ready = true;

    if (s_state.enabled) {
        err = run_startup_color_cycle();
        if (err != ESP_OK) {
            return err;
        }
    }

    if (xTaskCreate(rgb_status_task, "rgb_status", 1536, NULL, 4,
                    &s_led_task) != pdPASS) {
        s_led_ready = false;
        ESP_LOGE(TAG, "Could not create RGB status task");
        return ESP_ERR_NO_MEM;
    }
    ESP_LOGI(TAG,
             "RGB status ready (enabled=%s brightness=%u interval=%lu ms)",
             s_state.enabled ? "true" : "false", s_state.brightness,
             (unsigned long)s_state.interval_ms);
    return ESP_OK;
}

esp_err_t rgb_status_set_config(bool enabled, uint8_t brightness,
                                uint32_t interval_ms)
{
    if (brightness < RGB_MIN_BRIGHTNESS ||
        interval_ms < RGB_MIN_INTERVAL_MS ||
        interval_ms > RGB_MAX_INTERVAL_MS) {
        return ESP_ERR_INVALID_ARG;
    }

    nvs_handle_t nvs;
    esp_err_t err = nvs_open(RGB_NVS_NAMESPACE, NVS_READWRITE, &nvs);
    if (err != ESP_OK) {
        return err;
    }
    err = nvs_set_u8(nvs, "enabled", enabled ? 1 : 0);
    if (err == ESP_OK) {
        err = nvs_set_u8(nvs, "brightness", brightness);
    }
    if (err == ESP_OK) {
        err = nvs_set_u32(nvs, "interval", interval_ms);
    }
    if (err == ESP_OK) {
        err = nvs_commit(nvs);
    }
    nvs_close(nvs);
    if (err != ESP_OK) {
        return err;
    }

    portENTER_CRITICAL(&s_state_lock);
    s_state.enabled = enabled;
    s_state.brightness = brightness;
    s_state.interval_ms = interval_ms;
    portEXIT_CRITICAL(&s_state_lock);
    if (s_led_task != NULL) {
        xTaskNotifyGive(s_led_task);
    }
    ESP_LOGI(TAG,
             "RGB settings saved (enabled=%s brightness=%u interval=%lu ms)",
             enabled ? "true" : "false", brightness,
             (unsigned long)interval_ms);
    return ESP_OK;
}

esp_err_t rgb_status_reset_config(void)
{
    return rgb_status_set_config(true, RGB_DEFAULT_BRIGHTNESS,
                                 RGB_DEFAULT_INTERVAL_MS);
}

void rgb_status_get_config(bool *enabled, uint8_t *brightness,
                           uint32_t *interval_ms)
{
    rgb_state_t state;
    snapshot_state(&state);
    if (enabled != NULL) {
        *enabled = state.enabled;
    }
    if (brightness != NULL) {
        *brightness = state.brightness;
    }
    if (interval_ms != NULL) {
        *interval_ms = state.interval_ms;
    }
}

void rgb_status_sleep(void)
{
    /* WS2812 latches its last color and keeps glowing in deep sleep.
     * Stop the painter task, let an in-flight refresh finish, then zero it. */
    s_sleeping = true;
    if (s_led_task != NULL) {
        xTaskNotifyGive(s_led_task);
    }
    vTaskDelay(pdMS_TO_TICKS(30));
    if (s_led_ready) {
        (void)apply_color((rgb_color_t){0});
    }
}

void rgb_status_set_mcp_state(bool ready, bool fault)
{
    rgb_status_set_bus_state(ready, fault, false, false, false);
}

void rgb_status_set_bus_state(bool ready, bool fault, bool no_ack,
                              bool wait_bus, bool all_offline)
{
    portENTER_CRITICAL(&s_state_lock);
    s_state.ready = ready;
    s_state.fault = fault || !ready;
    s_state.no_ack = no_ack && !s_state.fault;
    s_state.wait_bus = wait_bus && !s_state.fault && !s_state.no_ack;
    s_state.all_offline = all_offline;
    portEXIT_CRITICAL(&s_state_lock);
    if (s_led_task != NULL) {
        xTaskNotifyGive(s_led_task);
    }
}

void rgb_status_note_rx(void)
{
    portENTER_CRITICAL(&s_state_lock);
    s_state.last_rx_us = esp_timer_get_time();
    portEXIT_CRITICAL(&s_state_lock);
}

void rgb_status_note_tx(void)
{
    portENTER_CRITICAL(&s_state_lock);
    s_state.last_tx_us = esp_timer_get_time();
    portEXIT_CRITICAL(&s_state_lock);
}

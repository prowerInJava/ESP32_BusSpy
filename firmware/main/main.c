#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>

#include "esp_err.h"
#include "esp_log.h"
#include "esp_app_desc.h"
#include "esp_sleep.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/event_groups.h"
#include "freertos/task.h"
#include "nvs_flash.h"

#include "board.h"
#include "bstp_link.h"
#include "clock_sync.h"
#include "clock_ref.h"
#include "mcp2518fd.h"
#include "driver/gpio.h"
#include "driver/rtc_io.h"
#include "oled.h"
#include "rgb_status.h"
#include "usb_link.h"
#include "wifi_portal.h"

static const char *TAG = "busspy";
static bool s_oled_ready;
static EventGroupHandle_t s_status_events;

#define WIFI_SETUP_DISCOVERY_WINDOW_MS 120000
#define WIFI_SETUP_CLIENT_IDLE_TIMEOUT_MS 30000
#define NO_ACK_SLEEP_TIMEOUT_MS 120000
#if CONFIG_BUSSPY_HW_SINGLE_MCP
#define CHANNEL_SUMMARY "CAN-FD 1"
#else
#define CHANNEL_SUMMARY "CAN-FD 1 + 2"
#endif

static void init_nvs(void)
{
    esp_err_t err = nvs_flash_init();
    if (err == ESP_ERR_NVS_NO_FREE_PAGES ||
        err == ESP_ERR_NVS_NEW_VERSION_FOUND) {
        ESP_LOGW(TAG, "NVS reinitialize (%s)", esp_err_to_name(err));
        ESP_ERROR_CHECK(nvs_flash_erase());
        err = nvs_flash_init();
    }
    ESP_ERROR_CHECK(err);
}

static void show_boot_screen(void)
{
    ESP_LOGI(TAG, "OLED: BusSpy / CAN-FD / BOOTING...");
    if (!s_oled_ready) {
        return;
    }

    /* Overwrite every GDDRAM page before drawing; the panel keeps RAM
     * across an ESP32 reset. */
    const esp_err_t err = oled_fill(0x00);
    if (err != ESP_OK) {
        s_oled_ready = false;
        ESP_LOGW(TAG, "OLED unavailable; continuing headless: %s",
                 esp_err_to_name(err));
        return;
    }
    oled_clear_buffer();
    oled_draw_text("BusSpy", 46, 16);
    oled_draw_text("CAN-FD", 46, 34);
    oled_draw_text("BOOTING...", 34, 52);
    const esp_err_t flush_err = oled_flush();
    if (flush_err != ESP_OK) {
        s_oled_ready = false;
        ESP_LOGW(TAG, "OLED unavailable; continuing headless: %s",
                 esp_err_to_name(flush_err));
    }
}

static void show_status(const char *line1, const char *line2,
                        const char *line3, const char *line4)
{
    ESP_LOGI(TAG, "OLED status: %s | %s | %s | %s",
             line1, line2, line3, line4);
    if (!s_oled_ready) {
        return;
    }

    oled_clear_buffer();
    oled_draw_text(line1, 2, 2);
    oled_draw_text(line2, 2, 18);
    oled_draw_text(line3, 2, 34);
    oled_draw_text(line4, 2, 50);
    const esp_err_t err = oled_flush();
    if (err != ESP_OK) {
        s_oled_ready = false;
        ESP_LOGW(TAG, "OLED unavailable; continuing headless: %s",
                 esp_err_to_name(err));
    }
}

static int isqrt_int(int value)
{
    int root = 0;
    while ((root + 1) * (root + 1) <= value) {
        root++;
    }
    return root;
}

static void draw_wifi_arc(int cx, int cy, int radius)
{
    for (int x = -radius; x <= radius; x++) {
        const int y = isqrt_int(radius * radius - x * x);
        oled_set_pixel(cx + x, cy - y, true);
        if ((x & 1) == 0) {
            oled_set_pixel(cx + x, cy - y - 1, true);
        }
    }
}

static void format_rate(char *buffer, size_t size, uint32_t kbps)
{
    if (kbps >= 1000 && (kbps % 1000) == 0) {
        snprintf(buffer, size, "%luM", (unsigned long)(kbps / 1000));
    } else {
        snprintf(buffer, size, "%luk", (unsigned long)kbps);
    }
}

static void draw_wifi_icon(void)
{
    const int right = OLED_WIDTH - 2;
    const int bottom = 9;
    const bool enabled = wifi_portal_is_enabled();
    if (!enabled) {
        /* Classic Wi-Fi fan with a diagonal slash. */
        const int cx = right - 8;
        const int cy = bottom;
        oled_set_pixel(cx, cy, true);
        oled_set_pixel(cx + 1, cy, true);
        draw_wifi_arc(cx, cy, 4);
        draw_wifi_arc(cx, cy, 7);
        oled_draw_line(cx - 7, 1, cx + 7, bottom);
        return;
    }
    /* The board is normally an AP without a router link, so there is no
     * meaningful RSSI.  Show the configured TX power instead: 1 bar per
     * 6 dBm above the 2 dBm default (2..7→1, 8..13→2, 14..19→3, 20→4). */
    int bars = 1 + (wifi_portal_get_tx_power() - 2) / 6;
    if (bars < 1) {
        bars = 1;
    } else if (bars > 4) {
        bars = 4;
    }
    for (int i = 0; i < bars; i++) {
        const int height = 2 + i * 2;
        const int x = right - 12 + i * 3;
        for (int y = bottom - height; y <= bottom; y++) {
            oled_set_pixel(x, y, true);
            oled_set_pixel(x + 1, y, true);
        }
    }
}

static void boot_step(const char *item, const char *result)
{
    ESP_LOGI(TAG, "Self-test: %s %s", item, result);
    if (!s_oled_ready) {
        vTaskDelay(pdMS_TO_TICKS(140));
        return;
    }

    oled_clear_buffer();
    oled_draw_text("BusSpy", 2, 2);
    oled_draw_text("SELF TEST", 2, 18);
    oled_draw_text(item, 2, 34);
    oled_draw_text(result, 66, 34);
    const esp_err_t err = oled_flush();
    if (err != ESP_OK) {
        s_oled_ready = false;
        ESP_LOGW(TAG, "OLED unavailable; continuing headless: %s",
                 esp_err_to_name(err));
    }
    vTaskDelay(pdMS_TO_TICKS(140));
}

#if CONFIG_BUSSPY_DEEP_SLEEP
static void enter_deep_sleep(const char *reason, const char *line3,
                             const char *line4)
{
    show_status("BusSpy", CHANNEL_SUMMARY, line3, line4);
    if (s_oled_ready) {
        const esp_err_t contrast_err = oled_set_contrast(0x7F);
        if (contrast_err != ESP_OK) {
            s_oled_ready = false;
            ESP_LOGW(TAG, "OLED contrast update failed: %s",
                     esp_err_to_name(contrast_err));
        }
    }
    /* BOOT (GPIO0) is an active-low strap. Enable its internal pull-up and
     * only arm it as a wake source when it is released. */
    const gpio_config_t boot_cfg = {
        .pin_bit_mask = 1ULL << BOARD_BOOT_GPIO,
        .mode = GPIO_MODE_INPUT,
        .pull_up_en = GPIO_PULLUP_ENABLE,
        .pull_down_en = GPIO_PULLUP_DISABLE,
        .intr_type = GPIO_INTR_DISABLE,
    };
    gpio_config(&boot_cfg);
    rtc_gpio_init(BOARD_BOOT_GPIO);
    rtc_gpio_set_direction(BOARD_BOOT_GPIO, RTC_GPIO_MODE_INPUT_ONLY);
    rtc_gpio_pullup_en(BOARD_BOOT_GPIO);
    rtc_gpio_pulldown_dis(BOARD_BOOT_GPIO);
    vTaskDelay(pdMS_TO_TICKS(50));
    if (gpio_get_level(BOARD_BOOT_GPIO) != 0) {
        (void)esp_sleep_enable_ext1_wakeup_io(
            1ULL << BOARD_BOOT_GPIO, ESP_EXT1_WAKEUP_ANY_LOW);
    } else {
        ESP_LOGW(TAG, "BOOT pin low at sleep; reset-only wake");
    }
    ESP_LOGI(TAG, "Entering deep sleep (%s)", reason);
    rgb_status_sleep();
    esp_deep_sleep_start();
}
#endif

static const uint8_t s_channels[MCP2518FD_COUNT] = {
    0,
#if MCP2518FD_COUNT > 1
    3,
#endif
};
static bool s_configured[MCP2518FD_COUNT];

static void status_task(void *arg)
{
    (void)arg;
    unsigned page = 0;
#if CONFIG_BUSSPY_DEEP_SLEEP
    int64_t no_ack_since_us = 0;
#endif
    while (true) {
        bool ready[MCP2518FD_COUNT];
        bool offline[MCP2518FD_COUNT];
        bool listen[MCP2518FD_COUNT];
        bool no_ack[MCP2518FD_COUNT];
        bool bus_fault[MCP2518FD_COUNT];
        bool ack_confirmed[MCP2518FD_COUNT];
        bool wait_bus[MCP2518FD_COUNT];
        uint32_t rx[MCP2518FD_COUNT], tx[MCP2518FD_COUNT], fail[MCP2518FD_COUNT];
        bool any_ready = false, any_fault = false, any_no_ack = false;
        bool any_wait = false, all_offline = true;
#if CONFIG_BUSSPY_DEEP_SLEEP
        bool all_no_ack = true;
#endif
        for (unsigned i = 0; i < MCP2518FD_COUNT; i++) {
            mcp2518fd_t *dev = mcp2518fd_get(i);
            bstp_link_get_counters(s_channels[i], &rx[i], &tx[i], &fail[i]);
            ready[i] = mcp2518fd_is_ready(dev);
            offline[i] = ready[i] && mcp2518fd_is_offline(dev);
            listen[i] = ready[i] && !offline[i] &&
                        mcp2518fd_get_ctrl_mode(dev) == MCP_MODE_LISTEN_ONLY;
            if (ready[i]) {
                mcp2518fd_poll_timestamp(dev);
            }
            const uint32_t trec = ready[i] ? mcp2518fd_debug_trec(dev) : 0;
            const bool controller_fault =
                (trec & ((1u << 21) | (1u << 20) | (1u << 19))) != 0;
            no_ack[i] = bstp_link_bus_fault(s_channels[i]) ||
                        (controller_fault && rx[i] == 0);
            bus_fault[i] = controller_fault && !no_ack[i];
            ack_confirmed[i] = bstp_link_bus_ack_confirmed(s_channels[i]);
            wait_bus[i] = ready[i] && !offline[i] && !listen[i] &&
                          !bus_fault[i] && !no_ack[i] && !ack_confirmed[i];
            any_ready |= ready[i];
            any_fault |= bus_fault[i] || !ready[i];
            any_no_ack |= no_ack[i];
            any_wait |= wait_bus[i];
            all_offline = all_offline && ready[i] && offline[i];
#if CONFIG_BUSSPY_DEEP_SLEEP
            all_no_ack = all_no_ack && ready[i] && !offline[i] &&
                         !listen[i] && no_ack[i];
#endif
        }
        (void)clock_sync_sample();
        rgb_status_set_bus_state(any_ready, any_fault, any_no_ack,
                                 any_wait, all_offline);
        mcp2518fd_t *dev = mcp2518fd_get(page);
        const char *state = !ready[page] ? "BUS FAIL" :
            offline[page] ? "OFFLINE" :
            listen[page] ? "LISTEN" :
            bus_fault[page] ? "BUS FAULT" : no_ack[page] ? "NO ACK" :
            wait_bus[page] ? "WAIT BUS" : "READY";
        char detail[40], arb[16], data[16];
        format_rate(arb, sizeof(arb), mcp2518fd_arb_kbps(dev));
        format_rate(data, sizeof(data), mcp2518fd_data_kbps(dev));
        if (mcp2518fd_get_ctrl_type(dev) == MCP_CTRL_CLASSIC) {
            snprintf(detail, sizeof(detail), "%s", arb);
        } else {
            snprintf(detail, sizeof(detail), "%s-%s", arb, data);
        }
        uint8_t mode = MCP_TDC_OFF;
        int8_t offset = 0;
        (void)mcp2518fd_get_tdc(dev, &mode, &offset);
        const char *tdc = mode == MCP_TDC_AUTO ? "AUTO" :
                          mode == MCP_TDC_MANUAL ? "MAN" : "OFF";
        const bool host_connected = bstp_link_host_connected();
#if CONFIG_BUSSPY_DEEP_SLEEP
        const int64_t now_us = esp_timer_get_time();
        const bool ap_client_connected =
            s_status_events != NULL &&
            (xEventGroupGetBits(s_status_events) &
             WIFI_PORTAL_AP_CLIENT_BIT) != 0;
        if (!all_no_ack || host_connected || ap_client_connected) {
            no_ack_since_us = 0;
        } else if (no_ack_since_us == 0) {
            no_ack_since_us = now_us;
        }
        if (no_ack_since_us != 0 &&
            now_us - no_ack_since_us >=
                (int64_t)NO_ACK_SLEEP_TIMEOUT_MS * 1000) {
            enter_deep_sleep("all channels NO ACK", "NO ACK", "SLEEP");
        }
#endif
        ESP_LOGI(TAG, "CAN-FD %u (CH%u): %s %s TDC=%s RX=%lu TX=%lu ERR=%lu SYNC=%s",
                 page + 1, s_channels[page], state, detail, tdc,
                 (unsigned long)rx[page], (unsigned long)tx[page],
                 (unsigned long)fail[page],
                 clock_sync_channel_valid(page) ? "OK" : "LOST");
        if (s_oled_ready) {
            char channel[16], rx_text[12], tx_text[12], err_text[12];
            snprintf(channel, sizeof(channel), "CAN-FD %u", page + 1);
            snprintf(rx_text, sizeof(rx_text), "%lu", (unsigned long)rx[page]);
            snprintf(tx_text, sizeof(tx_text), "%lu", (unsigned long)tx[page]);
            snprintf(err_text, sizeof(err_text), "%lu", (unsigned long)fail[page]);
            oled_clear_buffer();
            oled_draw_text(channel, 0, 1);
            oled_draw_text(state, 66, 10);
            oled_draw_text(detail, 0, 10);
            oled_draw_text("TDC", 0, 19);
            oled_draw_text(tdc, 66, 19);
            oled_draw_text("RX", 0, 28);
            oled_draw_text(rx_text, 66, 28);
            oled_draw_text("TX", 0, 37);
            oled_draw_text(tx_text, 66, 37);
            oled_draw_text("ERR", 0, 46);
            oled_draw_text(err_text, 66, 46);
            oled_draw_text("HOST", 0, 55);
            oled_draw_text(host_connected ? "UP" : "DOWN", 66, 55);
            draw_wifi_icon();
            const esp_err_t err = oled_flush();
            if (err != ESP_OK) {
                s_oled_ready = false;
                ESP_LOGW(TAG, "OLED unavailable; continuing headless: %s",
                         esp_err_to_name(err));
            }
        }
        page = (page + 1) % MCP2518FD_COUNT;
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}

static void can_rx_task(void *arg)
{
    const unsigned index = (unsigned)(uintptr_t)arg;
    mcp2518fd_t *dev = mcp2518fd_get(index);
    while (true) {
        if (!mcp2518fd_is_ready(dev) || mcp2518fd_is_offline(dev)) {
            vTaskDelay(pdMS_TO_TICKS(20));
            continue;
        }
        mcp2518fd_frame_t frames[8];
        size_t count = 0;
        for (int i = 0; i < 8; i++) {
            const esp_err_t err = mcp2518fd_receive(dev, &frames[count]);
            if (err == ESP_OK) {
                frames[count].timestamp_us = clock_sync_local_to_master(
                    index, frames[count].timestamp_us,
                    frames[count].timestamp_generation);
                count++;
            } else if (err == ESP_ERR_NOT_FOUND) {
                break;
            } else {
                ESP_LOGW(TAG, "CAN-FD %u RX error: %s", index + 1,
                         esp_err_to_name(err));
                break;
            }
        }
        if (count > 0) {
            rgb_status_note_rx();
            bstp_link_send_rx_batch(frames, count, s_channels[index]);
        }
        vTaskDelay(1);
    }
}

static esp_err_t init_controller(unsigned index)
{
    mcp2518fd_t *dev = mcp2518fd_get(index);
    clock_sync_invalidate(index);
    esp_err_t err = mcp2518fd_init(dev);
    if (err == ESP_OK) {
        err = mcp2518fd_set_normal(dev);
    }
    s_configured[index] = err == ESP_OK;
    return err;
}

static void mcp_monitor_task(void *arg)
{
    const unsigned index = (unsigned)(uintptr_t)arg;
    mcp2518fd_t *dev = mcp2518fd_get(index);
    while (true) {
        if (!s_configured[index] || !mcp2518fd_is_ready(dev)) {
            if (init_controller(index) == ESP_OK) {
                ESP_LOGI(TAG, "CAN-FD %u recovered", index + 1);
            }
        }
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}

static void boot_button_task(void *arg)
{
    (void)arg;
    while (true) {
        if (gpio_get_level(BOARD_BOOT_GPIO) != 0) {
            vTaskDelay(pdMS_TO_TICKS(100));
            continue;
        }

        const int64_t pressed_at_us = esp_timer_get_time();
        ESP_LOGI(TAG, "Hold BOOT for 3 seconds to reset Wi-Fi/RGB settings");
        while (gpio_get_level(BOARD_BOOT_GPIO) == 0) {
            if (esp_timer_get_time() - pressed_at_us >= 3000000) {
                ESP_LOGW(TAG, "Resetting saved Wi-Fi and RGB settings");
                const esp_err_t wifi_err =
                    wifi_portal_reset_saved_settings();
                const esp_err_t rgb_err = rgb_status_reset_config();
                if (wifi_err != ESP_OK || rgb_err != ESP_OK) {
                    ESP_LOGE(TAG,
                             "Settings reset failed (wifi=%s rgb=%s)",
                             esp_err_to_name(wifi_err),
                             esp_err_to_name(rgb_err));
                    break;
                }
                ESP_LOGI(TAG,
                         "Settings reset to defaults; release BOOT to restart");
                while (gpio_get_level(BOARD_BOOT_GPIO) == 0) {
                    vTaskDelay(pdMS_TO_TICKS(50));
                }
                vTaskDelay(pdMS_TO_TICKS(100));
                ESP_LOGI(TAG, "BOOT released; restarting");
                esp_restart();
            }
            vTaskDelay(pdMS_TO_TICKS(50));
        }
        if (gpio_get_level(BOARD_BOOT_GPIO) != 0) {
            ESP_LOGI(TAG, "BOOT released; settings reset cancelled");
        }
    }
}

static void start_boot_button_task(void)
{
    const gpio_config_t boot_cfg = {
        .pin_bit_mask = 1ULL << BOARD_BOOT_GPIO,
        .mode = GPIO_MODE_INPUT,
        .pull_up_en = GPIO_PULLUP_ENABLE,
        .pull_down_en = GPIO_PULLDOWN_DISABLE,
        .intr_type = GPIO_INTR_DISABLE,
    };
    const esp_err_t err = gpio_config(&boot_cfg);
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "Could not configure BOOT button: %s",
                 esp_err_to_name(err));
        return;
    }
    if (xTaskCreate(boot_button_task, "boot_button", 3072, NULL, 3,
                    NULL) != pdPASS) {
        ESP_LOGE(TAG, "Could not create BOOT button task");
    }
}

void app_main(void)
{
#if CONFIG_BUSSPY_DEEP_SLEEP
    static const char power_policy[] = "auto-sleep";
#else
    static const char power_policy[] = "no-sleep";
#endif
    ESP_LOGI(TAG, "BusSpy product firmware %s starting (%s, reset=%d wake=%d)",
             esp_app_get_description()->version, power_policy,
             (int)esp_reset_reason(),
             (unsigned)esp_sleep_get_wakeup_causes());

    init_nvs();
    start_boot_button_task();
    const esp_err_t led_err = rgb_status_init();
    if (led_err != ESP_OK) {
        ESP_LOGE(TAG, "RGB status indicator unavailable: %s",
                 esp_err_to_name(led_err));
    }

    const esp_err_t oled_err = oled_init();
    s_oled_ready = oled_err == ESP_OK;
    if (!s_oled_ready) {
        ESP_LOGI(TAG, "OLED not detected; continuing without display (%s)",
                 esp_err_to_name(oled_err));
    }
    show_boot_screen();
    show_status("BusSpy", CHANNEL_SUMMARY, "INIT...", "");
    clock_sync_reset();

    s_status_events = xEventGroupCreate();
    if (s_status_events == NULL) {
        ESP_LOGE(TAG, "Could not create Wi-Fi status event group");
    } else {
        const esp_err_t wifi_err = wifi_portal_start(
            s_status_events, rgb_status_set_config, rgb_status_get_config);
        if (wifi_err != ESP_OK) {
            ESP_LOGE(TAG, "Wi-Fi configuration page unavailable: %s",
                     esp_err_to_name(wifi_err));
        }
    }

    /* Bring the host link up before CAN initialization so a controller or
     * transceiver fault is still diagnosable over BSTP/DEVICE_INFO. */
    ESP_ERROR_CHECK(bstp_link_start());
    const bool usb_ok = usb_link_start() == ESP_OK;
    if (!usb_ok) {
        ESP_LOGW(TAG, "Native USB CDC unavailable; UART0 BSTP remains active");
    }

    // A missing controller must not prevent the other channel from starting.
#if CONFIG_BUSSPY_DEEP_SLEEP
    const int64_t power_wait_start = esp_timer_get_time();
    int64_t last_ap_client_us = power_wait_start;
#endif
    uint32_t mcp_attempt = 0;
    bool initialized[MCP2518FD_COUNT] = {false};
    while (true) {
        bool any_ready = false;
        for (unsigned i = 0; i < MCP2518FD_COUNT; i++) {
            const esp_err_t err = init_controller(i);
            initialized[i] = err == ESP_OK;
            any_ready |= initialized[i];
            if (initialized[i]) {
                ESP_LOGI(TAG, "CAN-FD %u (CH%u) initialized", i + 1, s_channels[i]);
            } else if (mcp_attempt % 5 == 0) {
                ESP_LOGW(TAG, "CAN-FD %u not ready: %s", i + 1,
                         esp_err_to_name(err));
            }
        }
        if (any_ready) {
            bool init_fault = false;
            for (unsigned i = 0; i < MCP2518FD_COUNT; i++) {
                init_fault = init_fault || !initialized[i];
            }
            rgb_status_set_mcp_state(true, init_fault);
            break;
        }
        rgb_status_set_mcp_state(false, true);
        mcp_attempt++;
#if CONFIG_BUSSPY_DEEP_SLEEP
        const int64_t now_us = esp_timer_get_time();
        const int64_t waited_ms = (now_us - power_wait_start) / 1000;
        const bool ap_client_connected =
            s_status_events != NULL &&
            (xEventGroupGetBits(s_status_events) &
             WIFI_PORTAL_AP_CLIENT_BIT) != 0;
        if (ap_client_connected) {
            last_ap_client_us = now_us;
        }
        const int64_t ap_idle_ms = (now_us - last_ap_client_us) / 1000;
        if (waited_ms >= WIFI_SETUP_DISCOVERY_WINDOW_MS &&
            ap_idle_ms >= WIFI_SETUP_CLIENT_IDLE_TIMEOUT_MS) {
            enter_deep_sleep("MCP 5V absent; setup AP idle", "SLEEP",
                             "RESET/BOOT");
        }
#endif
        boot_step("MCP2518", "RETRY");
        vTaskDelay(pdMS_TO_TICKS(1000));
    }

    boot_step("CAN-FD 1", initialized[0] ? "OK" : "FAIL");
#if MCP2518FD_COUNT > 1
    boot_step("CAN-FD 2", initialized[1] ? "OK" : "FAIL");
#endif
    const bool clock_ok = clock_sync_sample();
    boot_step("CLOCK", clock_ok ? "OK" : "WARN");
    (void)clock_ref_start();
    boot_step("USB", usb_ok ? "OK" : "WARN");
    show_status("BusSpy", CHANNEL_SUMMARY, "STARTING", "");
    for (unsigned i = 0; i < MCP2518FD_COUNT; i++) {
        char rx_name[16], monitor_name[16];
        snprintf(rx_name, sizeof(rx_name), "can%u_rx", i + 1);
        snprintf(monitor_name, sizeof(monitor_name), "can%u_mon", i + 1);
        if (xTaskCreate(can_rx_task, rx_name, 4096, (void *)(uintptr_t)i,
                        7, NULL) != pdPASS) {
            ESP_LOGE(TAG, "Could not start CAN-FD %u RX task", i + 1);
        }
        if (xTaskCreate(mcp_monitor_task, monitor_name, 3072,
                        (void *)(uintptr_t)i, 3, NULL) != pdPASS) {
            ESP_LOGE(TAG, "Could not start CAN-FD %u monitor task", i + 1);
        }
    }
    if (xTaskCreate(status_task, "status", 4096, NULL, 4, NULL) != pdPASS) {
        ESP_LOGE(TAG, "Could not start status task");
    }

    while (true) {
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}

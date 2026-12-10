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
#include "oled.h"
#include "rgb_status.h"
#include "usb_link.h"
#include "wifi_portal.h"

static const char *TAG = "busspy";
static bool s_oled_ready;
static EventGroupHandle_t s_status_events;

#define WIFI_SETUP_DISCOVERY_WINDOW_MS 120000
#define WIFI_SETUP_CLIENT_IDLE_TIMEOUT_MS 30000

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

/* Two-column status page: labels on the left, values right-aligned. */
static void status_task(void *arg)
{
    (void)arg;
    char rx_text[12];
    char tx_text[12];
    char err_text[12];
    while (true) {
        uint32_t rx, tx, fail;
        bstp_link_get_counters(&rx, &tx, &fail);
        mcp2518fd_poll_timestamp();
        (void)clock_sync_sample();
        const bool ready = mcp2518fd_is_ready();
        const uint32_t trec = ready ? mcp2518fd_debug_trec() : 0;
        const bool controller_fault =
            (trec & ((1u << 21) | (1u << 20) | (1u << 19))) != 0;
        /* 探测器结果比错误计数器更能说明对端是否存在：没对端 ACK 时，
         * 自己的探测帧就会把 TEC 推成 error-passive/bus-off，看起来像
         * 总线故障。从未收到过任何帧时统一报 NO ACK；只有确实见过对端
         * 报文、控制器又报错时才报真正的 BUS FAULT。 */
        const bool probe_fault = bstp_link_bus_fault();
        const bool peer_seen = rx > 0;
        const bool no_ack = probe_fault || (controller_fault && !peer_seen);
        const bool bus_fault = controller_fault && !no_ack;
        rgb_status_set_bus_state(ready, bus_fault, no_ack);
        const char *state = !ready ? "BUS FAIL" :
                            (mcp2518fd_is_offline() ? "OFFLINE" :
                             (mcp2518fd_get_ctrl_mode() == MCP_MODE_LISTEN_ONLY
                                  ? "LISTEN" :
                              (bus_fault ? "BUS FAULT" :
                               (no_ack ? "NO ACK" : "READY"))));
        char detail_text[40];
        char arb_text[16];
        char data_text[16];
        format_rate(arb_text, sizeof(arb_text), mcp2518fd_arb_kbps());
        if (mcp2518fd_get_ctrl_type() == MCP_CTRL_CLASSIC) {
            snprintf(detail_text, sizeof(detail_text), "%s", arb_text);
        } else {
            format_rate(data_text, sizeof(data_text),
                        mcp2518fd_data_kbps());
            snprintf(detail_text, sizeof(detail_text), "%s-%s",
                     arb_text, data_text);
        }
        const char *detail = (!ready || bus_fault) ? "NOT READY"
                                                   : detail_text;
        uint8_t mode = MCP_TDC_OFF;
        int8_t offset = 0;
        mcp2518fd_get_tdc(&mode, &offset);
        (void)offset;
        const char *tdc = mode == MCP_TDC_AUTO ? "AUTO" :
                          mode == MCP_TDC_MANUAL ? "MAN" : "OFF";
        snprintf(rx_text, sizeof(rx_text), "%lu", (unsigned long)rx);
        snprintf(tx_text, sizeof(tx_text), "%lu", (unsigned long)tx);
        snprintf(err_text, sizeof(err_text), "%lu", (unsigned long)fail);

        const bool host_connected = bstp_link_host_connected();
        ESP_LOGI(TAG,
                 "OLED status: BusSpy=%s CH0=%s TDC=%s RX=%s TX=%s ERR=%s HOST=%s",
                 state, detail, tdc, rx_text, tx_text, err_text,
                 host_connected ? "UP" : "DOWN");
        if (s_oled_ready) {
            oled_clear_buffer();
            oled_draw_text("BusSpy", 0, 1);
            oled_draw_text(state, 66, 1);
            oled_draw_text("CH0", 0, 10);
            oled_draw_text(detail, 66, 10);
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
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}

/* Poll RX FIFO1 and forward frames to the host over BSTP. */
static void can_rx_task(void *arg)
{
    (void)arg;
    while (true) {
        mcp2518fd_frame_t frames[8];
        size_t count = 0;
        for (int i = 0; i < 8; i++) {
            const esp_err_t err = mcp2518fd_receive(&frames[count]);
            if (err == ESP_OK) {
                count++;
            } else if (err == ESP_ERR_NOT_FOUND) {
                break;
            } else {
                ESP_LOGW(TAG, "CAN RX error: %s", esp_err_to_name(err));
                break;
            }
        }
        if (count > 0) {
            rgb_status_note_rx();
            bstp_link_send_rx_batch(frames, count, 0);
        }
        vTaskDelay(1);  // at least one tick even if the tick rate is low
    }
}

/* Recover a controller that lost power/SPI after boot. */
static void mcp_monitor_task(void *arg)
{
    (void)arg;
    while (true) {
        if (!mcp2518fd_is_ready()) {
            if (mcp2518fd_init() == ESP_OK &&
                mcp2518fd_set_normal() == ESP_OK) {
                ESP_LOGI(TAG, "MCP2518FD recovered");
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
    ESP_LOGI(TAG, "BusSpy product firmware %s starting (reset=%d wake=%d)",
             esp_app_get_description()->version,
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
    show_status("BusSpy", "CAN-FD 1", "INIT...", "");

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

    /* Keep retrying both controller init and Normal mode. The MCP2518FD
     * controller can answer SPI before its 5 V transceiver rail is present;
     * set_normal() then fails. Poll quickly for a short window so a late 5 V
     * rail recovers without reset, then fall back to slow idle polling. */
    const int64_t power_wait_start = esp_timer_get_time();
    int64_t last_ap_client_us = power_wait_start;
    uint32_t mcp_attempt = 0;
    while (true) {
        const esp_err_t init_err = mcp2518fd_init();
        const esp_err_t tdc_err = init_err == ESP_OK
                                      ? mcp2518fd_set_tdc(MCP_TDC_OFF, 0)
                                      : init_err;
        const esp_err_t normal_err = tdc_err == ESP_OK
                                         ? mcp2518fd_set_normal()
                                         : tdc_err;
        if (normal_err == ESP_OK) {
            rgb_status_set_mcp_state(true, false);
            ESP_LOGI(TAG, "MCP2518FD initialized and CAN-FD is ready");
            break;
        }
        rgb_status_set_mcp_state(false, true);
        mcp_attempt++;
        if (mcp_attempt == 1 || mcp_attempt % 5 == 0) {
            ESP_LOGW(TAG,
                     "MCP2518FD not ready (init=%s tdc=%s normal=%s); retrying",
                     esp_err_to_name(init_err), esp_err_to_name(tdc_err),
                     esp_err_to_name(normal_err));
        }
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
            /* Give the user a dim, readable hint, then deep-sleep. Reset or
             * BOOT (GPIO0 low) wakes the board and retries from scratch. Keep
             * the setup page available while a client is connected. */
            show_status("BusSpy", "CAN-FD 1", "SLEEP", "RESET/BOOT");
            if (s_oled_ready) {
                const esp_err_t contrast_err = oled_set_contrast(0x0F);
                if (contrast_err != ESP_OK) {
                    s_oled_ready = false;
                    ESP_LOGW(TAG, "OLED contrast update failed: %s",
                             esp_err_to_name(contrast_err));
                }
            }
            /* BOOT (GPIO0) is an active-low strap. Enable its internal
             * pull-up and only arm it as a wake source when it is released;
             * otherwise a floating/low pin wakes deep sleep immediately and
             * the board looks like it never slept. Reset always wakes. */
            const gpio_config_t boot_cfg = {
                .pin_bit_mask = 1ULL << BOARD_BOOT_GPIO,
                .mode = GPIO_MODE_INPUT,
                .pull_up_en = GPIO_PULLUP_ENABLE,
                .pull_down_en = GPIO_PULLDOWN_DISABLE,
                .intr_type = GPIO_INTR_DISABLE,
            };
            gpio_config(&boot_cfg);
            vTaskDelay(pdMS_TO_TICKS(50));
            if (gpio_get_level(BOARD_BOOT_GPIO) != 0) {
                (void)esp_sleep_enable_ext1_wakeup_io(
                    1ULL << BOARD_BOOT_GPIO, ESP_EXT1_WAKEUP_ANY_LOW);
            } else {
                ESP_LOGW(TAG, "BOOT pin low at sleep; reset-only wake");
            }
            ESP_LOGI(TAG,
                     "Entering deep sleep (MCP 5V absent; setup AP idle)");
            rgb_status_sleep();
            esp_deep_sleep_start();
        }
        boot_step("MCP2518",
                  init_err == ESP_OK ? "NOT READY" : "RETRY");
        vTaskDelay(pdMS_TO_TICKS(1000));
    }

    boot_step("MCP2518", "OK");

    /* Establish the MCP/ESP mapping before cyclic slots are created. */
    clock_sync_reset();
    const bool clock_ok = clock_sync_sample();
    boot_step("CLOCK", clock_ok ? "OK" : "WARN");

    const uint32_t trec = mcp2518fd_debug_trec();
    const bool initial_bus_fault =
        (trec & ((1u << 21) | (1u << 20) | (1u << 19))) != 0;
    rgb_status_set_mcp_state(true, initial_bus_fault);
    boot_step("BUS", initial_bus_fault ? "WARN" : "OK");
    (void)clock_ref_start();
    boot_step("USB", usb_ok ? "OK" : "WARN");
    if (xTaskCreate(can_rx_task, "can_rx", 4096, NULL, 7, NULL) != pdPASS) {
        ESP_LOGE(TAG, "Could not start CAN RX task");
    }

    ESP_LOGI(TAG, "Ready: %lu kbit/s arb, %lu kbit/s data, type=%u mode=%u",
             (unsigned long)mcp2518fd_arb_kbps(),
             (unsigned long)mcp2518fd_data_kbps(),
             (unsigned)mcp2518fd_get_ctrl_type(),
             (unsigned)mcp2518fd_get_ctrl_mode());
    show_status("BusSpy", "READY", "500K-2M", "TDC OFF");
    if (xTaskCreate(status_task, "status", 4096, NULL, 4, NULL) != pdPASS) {
        ESP_LOGE(TAG, "Could not start status task");
    }
    if (xTaskCreate(mcp_monitor_task, "mcp_mon", 3072, NULL, 3, NULL) != pdPASS) {
        ESP_LOGE(TAG, "Could not start MCP monitor task");
    }

    while (true) {
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}

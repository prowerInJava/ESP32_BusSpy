#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "esp_err.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "nvs_flash.h"

#include "mcp2518fd.h"
#include "oled.h"

#define BUS_TEST_ID 0x123
#define BUS_PEER_ID 0x321
#define BUS_FD_ID 0x124
#define BUS_TX_PERIOD_MS 500
#define BUS_FD_PERIOD_MS 1000

static const char *TAG = "busspy";

static void init_nvs(void)
{
    esp_err_t err = nvs_flash_init();
    if (err == ESP_ERR_NVS_NO_FREE_PAGES ||
        err == ESP_ERR_NVS_NEW_VERSION_FOUND) {
        ESP_LOGW(TAG, "NVS needs to be reinitialized (%s)",
                 esp_err_to_name(err));
        ESP_ERROR_CHECK(nvs_flash_erase());
        err = nvs_flash_init();
    }
    ESP_ERROR_CHECK(err);
}

static void show_boot_screen(void)
{
    /* Power-up rule: overwrite the entire panel before drawing anything.
     * GDDRAM survives an ESP32 reset and can otherwise show an old frame
     * until the first full flush. */
    ESP_ERROR_CHECK(oled_fill(0x00));

    oled_clear_buffer();
    oled_draw_text("BusSpy", 46, 16);
    oled_draw_text("CAN-FD", 46, 34);
    oled_draw_text("BOOTING...", 34, 52);
    ESP_ERROR_CHECK(oled_flush());
}

static void show_status(const char *line1, const char *line2,
                        const char *line3, const char *line4)
{
    oled_clear_buffer();
    oled_draw_text(line1, 2, 2);
    oled_draw_text(line2, 2, 18);
    oled_draw_text(line3, 2, 34);
    oled_draw_text(line4, 2, 50);
    ESP_ERROR_CHECK(oled_flush());
}

static void halt_with(const char *line)
{
    ESP_LOGE(TAG, "%s", line);
    show_status("BusSpy", "MCP TEST", line, "STOP");
    while (true) {
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}

static bool run_loopback_test(void)
{
    /*
     * Classic internal loopback: controller only, no transceiver/bus.
     * Send one 8-byte frame and read it back from RX FIFO1.
     */
    esp_err_t err = mcp2518fd_set_internal_loopback();
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "Could not enter internal loopback: %s",
                 esp_err_to_name(err));
        return false;
    }

    mcp2518fd_frame_t tx = {
        .id = BUS_TEST_ID,
        .dlc = 8,
        .extended = false,
        .fd = false,
        .brs = false,
        .data = {0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77},
    };
    err = mcp2518fd_send(&tx, pdMS_TO_TICKS(100));
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "Loopback TX failed: %s", esp_err_to_name(err));
        return false;
    }

    mcp2518fd_frame_t rx;
    for (int i = 0; i < 100; i++) {
        err = mcp2518fd_receive(&rx);
        if (err == ESP_OK) {
            break;
        }
        if (err != ESP_ERR_NOT_FOUND) {
            ESP_LOGE(TAG, "Loopback RX error: %s", esp_err_to_name(err));
            return false;
        }
        vTaskDelay(pdMS_TO_TICKS(1));
    }
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "Loopback RX timeout");
        return false;
    }

    const bool match = rx.id == tx.id && rx.dlc == tx.dlc &&
                       !rx.extended && !rx.fd &&
                       memcmp(rx.data, tx.data, tx.dlc) == 0;
    ESP_LOGI(TAG, "Loopback %s: id=0x%03lX dlc=%u data=%02X %02X %02X %02X "
                  "%02X %02X %02X %02X",
             match ? "PASS" : "FAIL", (unsigned long)rx.id, rx.dlc,
             rx.data[0], rx.data[1], rx.data[2], rx.data[3],
             rx.data[4], rx.data[5], rx.data[6], rx.data[7]);
    return match;
}

static bool run_fd_loopback_test(void)
{
    /*
     * CAN-FD internal loopback: 64 bytes, FDF=1, BRS=1.
     * Exercises the 2 Mbit/s data phase and the 64-byte object.
     */
    esp_err_t err = mcp2518fd_set_internal_loopback();
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "FD loopback mode failed: %s", esp_err_to_name(err));
        return false;
    }

    mcp2518fd_frame_t tx = {
        .id = BUS_FD_ID,
        .dlc = 64,
        .extended = false,
        .fd = true,
        .brs = true,
    };
    for (int i = 0; i < 64; i++) {
        tx.data[i] = (uint8_t)i;
    }

    err = mcp2518fd_send(&tx, pdMS_TO_TICKS(200));
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "FD loopback TX failed: %s", esp_err_to_name(err));
        return false;
    }

    mcp2518fd_frame_t rx;
    for (int i = 0; i < 200; i++) {
        err = mcp2518fd_receive(&rx);
        if (err == ESP_OK) {
            break;
        }
        if (err != ESP_ERR_NOT_FOUND) {
            ESP_LOGE(TAG, "FD loopback RX error: %s", esp_err_to_name(err));
            return false;
        }
        vTaskDelay(pdMS_TO_TICKS(1));
    }
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "FD loopback RX timeout");
        return false;
    }

    const bool match = rx.id == tx.id && rx.dlc == tx.dlc &&
                       rx.fd && rx.brs &&
                       memcmp(rx.data, tx.data, 64) == 0;
    ESP_LOGI(TAG, "FD loopback %s: id=0x%03lX dlc=%u fd=%d brs=%d",
             match ? "PASS" : "FAIL", (unsigned long)rx.id, rx.dlc,
             rx.fd, rx.brs);
    return match;
}

static void log_frame(const mcp2518fd_frame_t *frame)
{
    ESP_LOGI(TAG, "RX id=0x%03lX dlc=%u fd=%d brs=%d ext=%d",
             (unsigned long)frame->id, frame->dlc, frame->fd, frame->brs,
             frame->extended);
    if (frame->dlc > 0) {
        ESP_LOG_BUFFER_HEX_LEVEL(TAG, frame->data, frame->dlc, ESP_LOG_INFO);
    }
}

void app_main(void)
{
    ESP_LOGI(TAG, "BusSpy MCP2518FD bus test starting");

    init_nvs();

    ESP_ERROR_CHECK(oled_init());
    show_boot_screen();

    show_status("BusSpy", "MCP TEST", "INIT...", "");

    esp_err_t err = mcp2518fd_init();
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "MCP2518FD init failed: %s", esp_err_to_name(err));
        halt_with("MCP FAIL");
    }

    ESP_LOGI(TAG, "DEVID=0x%08lX OSC=0x%08lX",
             (unsigned long)mcp2518fd_debug_devinfo(),
             (unsigned long)mcp2518fd_debug_osc());

    show_status("BusSpy", "MCP OK", "LOOPBACK", "");
    while (!run_loopback_test()) {
        /* No transceiver 5 V keeps the MCP in Config mode. Retry when
         * power is applied instead of requiring a reflash. */
        show_status("BusSpy", "MCP OK", "CHECK 5V", "RETRY");
        vTaskDelay(pdMS_TO_TICKS(1000));
    }

    show_status("BusSpy", "MCP OK", "LOOP OK", "FD LOOP");
    while (!run_fd_loopback_test()) {
        show_status("BusSpy", "MCP OK", "FD FAIL", "RETRY");
        vTaskDelay(pdMS_TO_TICKS(1000));
    }

    show_status("BusSpy", "MCP OK", "FD OK", "BUS 500K");
    while ((err = mcp2518fd_set_normal()) != ESP_OK) {
        ESP_LOGW(TAG, "Normal mode not ready: %s", esp_err_to_name(err));
        show_status("BusSpy", "MCP OK", "CHECK 5V", "NORMAL");
        vTaskDelay(pdMS_TO_TICKS(1000));
    }

    ESP_LOGI(TAG, "Normal mode at 500 kbit/s; classic 0x%03X every %d ms, "
                  "FD 0x%03X 64B every %d ms",
             BUS_TEST_ID, BUS_TX_PERIOD_MS, BUS_FD_ID, BUS_FD_PERIOD_MS);
    ESP_LOGI(TAG, "USBCANFD: listen for 0x%03X, or send 0x%03X to this node",
             BUS_TEST_ID, BUS_PEER_ID);

    uint32_t sequence = 0;
    uint32_t tx_ok = 0;
    uint32_t tx_err = 0;
    uint32_t rx_count = 0;
    uint32_t fd_sequence = 0;
    uint32_t fd_tx_ok = 0;
    uint32_t fd_tx_err = 0;
    TickType_t last_tx = 0;
    TickType_t last_fd_tx = 0;
    TickType_t last_display = 0;

    while (true) {
        const TickType_t now = xTaskGetTickCount();

        if ((now - last_tx) >= pdMS_TO_TICKS(BUS_TX_PERIOD_MS)) {
            mcp2518fd_frame_t frame = {
                .id = BUS_TEST_ID,
                .dlc = 8,
                .extended = false,
                .fd = false,
                .brs = false,
            };
            frame.data[0] = (uint8_t)sequence;
            memset(&frame.data[1], 0xA5, 7);

            err = mcp2518fd_send(&frame, pdMS_TO_TICKS(100));
            if (err == ESP_OK) {
                tx_ok++;
            } else {
                tx_err++;
                ESP_LOGW(TAG, "TX failed (%s), TREC=0x%08lX",
                         esp_err_to_name(err),
                         (unsigned long)mcp2518fd_debug_trec());
            }
            sequence++;
            last_tx = now;
        }

        /*
         * CAN-FD bus frame: 64 bytes, FDF=1, BRS=0.
         * BRS stays off so a peer using 500 kbit/s data phase can receive;
         * the internal FD loopback already checked BRS=1 at 2 Mbit/s.
         */
        if ((now - last_fd_tx) >= pdMS_TO_TICKS(BUS_FD_PERIOD_MS)) {
            mcp2518fd_frame_t frame = {
                .id = BUS_FD_ID,
                .dlc = 64,
                .extended = false,
                .fd = true,
                .brs = false,
            };
            frame.data[0] = (uint8_t)fd_sequence;
            for (int i = 1; i < 64; i++) {
                frame.data[i] = (uint8_t)i;
            }
            err = mcp2518fd_send(&frame, pdMS_TO_TICKS(100));
            if (err == ESP_OK) {
                fd_tx_ok++;
            } else {
                fd_tx_err++;
                ESP_LOGW(TAG, "FD TX failed (%s), TREC=0x%08lX",
                         esp_err_to_name(err),
                         (unsigned long)mcp2518fd_debug_trec());
            }
            fd_sequence++;
            last_fd_tx = now;
        }

        for (int i = 0; i < 8; i++) {
            mcp2518fd_frame_t frame;
            err = mcp2518fd_receive(&frame);
            if (err == ESP_OK) {
                rx_count++;
                log_frame(&frame);
            } else if (err == ESP_ERR_NOT_FOUND) {
                break;
            } else {
                ESP_LOGW(TAG, "RX error: %s", esp_err_to_name(err));
                break;
            }
        }

        if ((now - last_display) >= pdMS_TO_TICKS(1000)) {
            char line3[16];
            char line4[16];
            snprintf(line3, sizeof(line3), "TX:%lu", (unsigned long)tx_ok);
            snprintf(line4, sizeof(line4), "RX:%lu", (unsigned long)rx_count);
            show_status("BusSpy", "BUS 500K", line3, line4);
            if (tx_err != 0) {
                ESP_LOGW(TAG, "tx_ok=%lu tx_err=%lu rx=%lu",
                         (unsigned long)tx_ok, (unsigned long)tx_err,
                         (unsigned long)rx_count);
            }
            last_display = now;
        }

        vTaskDelay(pdMS_TO_TICKS(10));
    }
}

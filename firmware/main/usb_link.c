#include "usb_link.h"

#include "esp_check.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "bstp_link.h"
#include "tinyusb.h"
#include "tinyusb_cdc_acm.h"
#include "tinyusb_default_config.h"

static const char *TAG = "usb_link";
static volatile bool s_dtr;

static void cdc_rx_cb(int itf, cdcacm_event_t *event)
{
    (void)event;
    uint8_t buffer[CONFIG_TINYUSB_CDC_RX_BUFSIZE + 1];
    size_t received = 0;
    if (tinyusb_cdcacm_read(itf, buffer, sizeof(buffer), &received) == ESP_OK &&
        received > 0) {
        bstp_link_usb_rx(buffer, received);
    }
}

static void cdc_line_state_cb(int itf, cdcacm_event_t *event)
{
    (void)itf;
    s_dtr = event->line_state_changed_data.dtr;
}

esp_err_t usb_link_start(void)
{
    const tinyusb_config_t tusb_config = TINYUSB_DEFAULT_CONFIG();
    ESP_RETURN_ON_ERROR(tinyusb_driver_install(&tusb_config), TAG,
                        "TinyUSB install failed");

    const tinyusb_config_cdcacm_t acm_config = {
        .cdc_port = TINYUSB_CDC_ACM_0,
        .callback_rx = cdc_rx_cb,
        .callback_rx_wanted_char = NULL,
        .callback_line_state_changed = cdc_line_state_cb,
        .callback_line_coding_changed = NULL,
    };
    ESP_RETURN_ON_ERROR(tinyusb_cdcacm_init(&acm_config), TAG,
                        "CDC ACM init failed");
    ESP_LOGI(TAG, "Native USB CDC ready: BusSpy CAN-FD");
    return ESP_OK;
}

bool usb_link_connected(void)
{
    return s_dtr;
}

esp_err_t usb_link_write(const uint8_t *data, size_t length)
{
    if (!s_dtr || data == NULL || length == 0) {
        return ESP_ERR_INVALID_STATE;
    }
    if (tinyusb_cdcacm_write_queue(TINYUSB_CDC_ACM_0, data, length) != length) {
        return ESP_ERR_NO_MEM;
    }
    return tinyusb_cdcacm_write_flush(TINYUSB_CDC_ACM_0, 0);
}

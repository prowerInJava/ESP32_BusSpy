#include <stdarg.h>
#include <stdio.h>

#include "usb_link.h"

#include "esp_check.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "bstp_link.h"
#include "tinyusb.h"
#include "tinyusb_cdc_acm.h"
#include "tinyusb_default_config.h"
#include "tusb.h"

static const char *TAG = "usb_link";
static volatile bool s_dtr;

static int mirrored_log_vprintf(const char *format, va_list args)
{
    char buffer[512];
    va_list copy;
    va_copy(copy, args);
    const int length = vsnprintf(buffer, sizeof(buffer), format, copy);
    va_end(copy);
    if (length > 0) {
        const size_t count = (size_t)length < sizeof(buffer)
                                 ? (size_t)length
                                 : sizeof(buffer) - 1;
        (void)tinyusb_cdcacm_write_queue(TINYUSB_CDC_ACM_1,
                                        (const uint8_t *)buffer, count);
        (void)tinyusb_cdcacm_write_flush(TINYUSB_CDC_ACM_1, 0);
    }
    return vfprintf(stdout, format, args);
}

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
    tinyusb_config_t tusb_config = TINYUSB_DEFAULT_CONFIG();
    /* Below the cyclic tasks: at priority 10 the USB task held the core across
     * a cyclic deadline and pushed the wake-up hundreds of microseconds late.
     * The cyclic task only needs the bus for one send per period, so the USB
     * task still gets the core for most of every millisecond. */
    tusb_config.task = TINYUSB_TASK_CUSTOM(
        TINYUSB_DEFAULT_TASK_SIZE, 5, TINYUSB_DEFAULT_TASK_AFFINITY);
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

    const tinyusb_config_cdcacm_t log_config = {
        .cdc_port = TINYUSB_CDC_ACM_1,
    };
    ESP_RETURN_ON_ERROR(tinyusb_cdcacm_init(&log_config), TAG,
                        "CDC log init failed");
    esp_log_set_vprintf(mirrored_log_vprintf);
    ESP_LOGI(TAG, "Native USB CDC ready: CDC0=BSTP CDC1=logs");
    return ESP_OK;
}

esp_err_t usb_link_stop(void)
{
    s_dtr = false;
    esp_log_set_vprintf(vprintf);
    return tinyusb_driver_uninstall();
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
    if (length > CONFIG_TINYUSB_CDC_TX_BUFSIZE) {
        return ESP_ERR_INVALID_SIZE;
    }
    /* CDC0 has one serialized writer; never enqueue a partial BSTP packet. */
    if (tud_cdc_n_write_available(TINYUSB_CDC_ACM_0) < length) {
        (void)tinyusb_cdcacm_write_flush(TINYUSB_CDC_ACM_0, 0);
        return ESP_ERR_NO_MEM;
    }
    if (tinyusb_cdcacm_write_queue(TINYUSB_CDC_ACM_0, data, length) != length) {
        return ESP_FAIL;
    }
    /* Acceptance into the FIFO succeeds even while USB is still transmitting. */
    (void)tinyusb_cdcacm_write_flush(TINYUSB_CDC_ACM_0, 0);
    return ESP_OK;
}

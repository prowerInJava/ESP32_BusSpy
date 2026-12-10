#ifndef WIFI_PORTAL_H
#define WIFI_PORTAL_H

#include <stdbool.h>
#include <stdint.h>

#include "esp_err.h"
#include "freertos/event_groups.h"

#define WIFI_PORTAL_AP_CLIENT_BIT (1U << 0)
#define WIFI_PORTAL_STA_CONNECTED_BIT (1U << 1)
#define WIFI_PORTAL_BLE_CONNECTED_BIT (1U << 2)

typedef esp_err_t (*wifi_portal_led_set_fn)(bool enabled, uint8_t brightness,
                                            uint32_t step_ms);
typedef void (*wifi_portal_led_get_fn)(bool *enabled, uint8_t *brightness,
                                       uint32_t *step_ms);

esp_err_t wifi_portal_start(EventGroupHandle_t status_events,
                            wifi_portal_led_set_fn led_set,
                            wifi_portal_led_get_fn led_get);
esp_err_t wifi_portal_reset_saved_settings(void);
/* Runtime radio switch: stopped Wi-Fi keeps the AP/HTTP state but removes all
 * 2.4 GHz activity, which is useful when checking CAN errors caused by RF. */
esp_err_t wifi_portal_set_enabled(bool enabled);
bool wifi_portal_is_enabled(void);
/* Max TX power in dBm (2..20).  Applied immediately only while the radio is
 * enabled; persisted for the next boot. */
esp_err_t wifi_portal_set_tx_power(int dbm);
int wifi_portal_get_tx_power(void);
/* STA RSSI in dBm, -120 when only the AP is up, 0 when the radio is off. */
int wifi_portal_get_rssi(void);

#endif

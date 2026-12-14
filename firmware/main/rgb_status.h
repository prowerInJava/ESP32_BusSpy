#pragma once

#include <stdbool.h>
#include <stdint.h>

#include "esp_err.h"

esp_err_t rgb_status_init(void);
esp_err_t rgb_status_set_config(bool enabled, uint8_t brightness,
                                uint32_t interval_ms);
esp_err_t rgb_status_reset_config(void);
void rgb_status_get_config(bool *enabled, uint8_t *brightness,
                           uint32_t *interval_ms);
void rgb_status_set_mcp_state(bool ready, bool fault);
void rgb_status_set_bus_state(bool ready, bool fault, bool no_ack,
                              bool wait_bus, bool all_offline);
void rgb_status_sleep(void);
void rgb_status_note_rx(void);
void rgb_status_note_tx(void);

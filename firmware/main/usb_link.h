#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "esp_err.h"

/* Start TinyUSB CDC ACM with BusSpy descriptors. */
esp_err_t usb_link_start(void);

/* Stop TinyUSB and release the USB PHY before a ROM download reset. */
esp_err_t usb_link_stop(void);

/* True when a host has opened the CDC port (DTR asserted). */
bool usb_link_connected(void);

/* Queue bytes to the CDC IN endpoint. */
esp_err_t usb_link_write(const uint8_t *data, size_t length);

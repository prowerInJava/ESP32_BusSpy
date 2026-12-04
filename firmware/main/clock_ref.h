#pragma once

#include <stdint.h>

#include "esp_err.h"

/* Start a PCNT monitor for MCP2518FD CLKO on BOARD_CAN1_CLKO_GPIO.
 * The expected output is configured by mcp2518fd.c as 4 MHz. */
esp_err_t clock_ref_start(void);

/* Latest measured CLKO frequency in Hz; 0 until the first 1 s window. */
uint32_t clock_ref_hz(void);

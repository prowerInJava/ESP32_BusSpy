#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#include "driver/gpio.h"
#include "driver/spi_master.h"
#include "esp_check.h"
#include "esp_err.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

#define W5500_SPI_HOST SPI3_HOST
#define W5500_PIN_SCK GPIO_NUM_18
#define W5500_PIN_MOSI GPIO_NUM_17
#define W5500_PIN_MISO GPIO_NUM_16
#define W5500_PIN_CS GPIO_NUM_47
#define W5500_PIN_INT GPIO_NUM_38
#define W5500_PIN_RESET GPIO_NUM_4

#define W5500_COMMON_BLOCK 0U
#define W5500_SOCKET0_REG_BLOCK 1U

#define REG_RTR 0x0019U
#define REG_PHYCFGR 0x002EU
#define REG_VERSIONR 0x0039U
#define REG_S0_MR 0x0000U

#define W5500_VERSION 0x04U
#define W5500_UDP_MODE 0x02U

static const char *TAG = "w5500_diag";
static spi_device_handle_t s_spi;

static esp_err_t w5500_transfer(uint16_t address, uint8_t block, bool read,
                                const uint8_t *write_data, uint8_t *read_data,
                                size_t length)
{
    if (length == 0 || length > 64 || block > 0x1FU) {
        return ESP_ERR_INVALID_ARG;
    }
    uint8_t tx[3 + 64] = {0};
    uint8_t rx[3 + 64] = {0};
    tx[0] = (uint8_t)(address >> 8);
    tx[1] = (uint8_t)address;
    tx[2] = (uint8_t)((block << 3) | (read ? 0U : 0x04U));
    if (!read) {
        if (write_data == NULL) {
            return ESP_ERR_INVALID_ARG;
        }
        memcpy(&tx[3], write_data, length);
    }
    spi_transaction_t transaction = {
        .length = (3 + length) * 8,
        .tx_buffer = tx,
        .rx_buffer = rx,
    };
    esp_err_t error = spi_device_transmit(s_spi, &transaction);
    if (error == ESP_OK && read) {
        if (read_data == NULL) {
            return ESP_ERR_INVALID_ARG;
        }
        memcpy(read_data, &rx[3], length);
    }
    return error;
}

static esp_err_t read_register(uint16_t address, uint8_t block,
                               uint8_t *data, size_t length)
{
    return w5500_transfer(address, block, true, NULL, data, length);
}

static esp_err_t write_register(uint16_t address, uint8_t block,
                                const uint8_t *data, size_t length)
{
    return w5500_transfer(address, block, false, data, NULL, length);
}

static esp_err_t read_u8(uint16_t address, uint8_t block, uint8_t *value)
{
    return read_register(address, block, value, 1);
}

static esp_err_t write_u8(uint16_t address, uint8_t block, uint8_t value)
{
    return write_register(address, block, &value, 1);
}

static esp_err_t read_u16(uint16_t address, uint8_t block, uint16_t *value)
{
    uint8_t bytes[2];
    esp_err_t error = read_register(address, block, bytes, sizeof(bytes));
    if (error == ESP_OK) {
        *value = (uint16_t)(((uint16_t)bytes[0] << 8) | bytes[1]);
    }
    return error;
}

static esp_err_t write_u16(uint16_t address, uint8_t block, uint16_t value)
{
    const uint8_t bytes[2] = {
        (uint8_t)(value >> 8),
        (uint8_t)value,
    };
    return write_register(address, block, bytes, sizeof(bytes));
}

static esp_err_t pulse_hardware_reset(void)
{
    esp_err_t error = gpio_set_level(W5500_PIN_RESET, 0);
    if (error != ESP_OK) {
        return error;
    }
    vTaskDelay(pdMS_TO_TICKS(10));
    error = gpio_set_level(W5500_PIN_RESET, 1);
    if (error != ESP_OK) {
        return error;
    }
    vTaskDelay(pdMS_TO_TICKS(100));
    return ESP_OK;
}

static esp_err_t setup_pins_and_spi(void)
{
    gpio_config_t reset_config = {
        .pin_bit_mask = 1ULL << W5500_PIN_RESET,
        .mode = GPIO_MODE_OUTPUT,
        .pull_up_en = GPIO_PULLUP_DISABLE,
        .pull_down_en = GPIO_PULLDOWN_DISABLE,
        .intr_type = GPIO_INTR_DISABLE,
    };
    ESP_RETURN_ON_ERROR(gpio_config(&reset_config), TAG, "configure RESET");
    ESP_RETURN_ON_ERROR(gpio_set_level(W5500_PIN_RESET, 1), TAG, "release RESET");

    gpio_config_t int_config = {
        .pin_bit_mask = 1ULL << W5500_PIN_INT,
        .mode = GPIO_MODE_INPUT,
        .pull_up_en = GPIO_PULLUP_ENABLE,
        .pull_down_en = GPIO_PULLDOWN_DISABLE,
        .intr_type = GPIO_INTR_DISABLE,
    };
    ESP_RETURN_ON_ERROR(gpio_config(&int_config), TAG, "configure INT");

    spi_bus_config_t bus_config = {
        .mosi_io_num = W5500_PIN_MOSI,
        .miso_io_num = W5500_PIN_MISO,
        .sclk_io_num = W5500_PIN_SCK,
        .quadwp_io_num = -1,
        .quadhd_io_num = -1,
        .max_transfer_sz = 3 + 64,
    };
    ESP_RETURN_ON_ERROR(spi_bus_initialize(W5500_SPI_HOST, &bus_config,
                                           SPI_DMA_CH_AUTO),
                        TAG, "initialize SPI3");

    spi_device_interface_config_t device_config = {
        .clock_speed_hz = 1 * 1000 * 1000,
        .mode = 0,
        .spics_io_num = W5500_PIN_CS,
        .queue_size = 1,
    };
    ESP_RETURN_ON_ERROR(spi_bus_add_device(W5500_SPI_HOST, &device_config,
                                           &s_spi),
                        TAG, "add W5500 SPI device");
    return ESP_OK;
}

static bool test_version_register(void)
{
    uint8_t version = 0;
    for (unsigned attempt = 0; attempt < 5; ++attempt) {
        if (read_u8(REG_VERSIONR, W5500_COMMON_BLOCK, &version) != ESP_OK) {
            ESP_LOGE(TAG, "FAIL: VERSIONR SPI read error");
            return false;
        }
        ESP_LOGI(TAG, "VERSIONR[%u] = 0x%02X", attempt + 1, version);
        if (version != W5500_VERSION) {
            ESP_LOGE(TAG, "FAIL: expected W5500 VERSIONR 0x04");
            return false;
        }
        vTaskDelay(pdMS_TO_TICKS(10));
    }
    ESP_LOGI(TAG, "PASS: chip ID and SPI read path");
    return true;
}

static bool test_spi_register_round_trip(void)
{
    uint16_t original = 0;
    const uint16_t pattern = 0x5AA5;
    uint16_t actual = 0;
    if (read_u16(REG_RTR, W5500_COMMON_BLOCK, &original) != ESP_OK) {
        ESP_LOGE(TAG, "FAIL: cannot read RTR");
        return false;
    }
    if (write_u16(REG_RTR, W5500_COMMON_BLOCK, pattern) != ESP_OK ||
        read_u16(REG_RTR, W5500_COMMON_BLOCK, &actual) != ESP_OK) {
        ESP_LOGE(TAG, "FAIL: SPI register write/read error");
        return false;
    }
    const bool matched = actual == pattern;
    ESP_LOGI(TAG, "%s: RTR write/read pattern 0x%04X (got 0x%04X)",
             matched ? "PASS" : "FAIL", pattern, actual);
    if (write_u16(REG_RTR, W5500_COMMON_BLOCK, original) != ESP_OK) {
        ESP_LOGE(TAG, "FAIL: RTR restore failed");
        return false;
    }
    uint16_t restored = 0;
    if (read_u16(REG_RTR, W5500_COMMON_BLOCK, &restored) != ESP_OK ||
        restored != original) {
        ESP_LOGE(TAG, "FAIL: RTR restore did not verify");
        return false;
    }
    ESP_LOGI(TAG, "PASS: restored RTR to 0x%04X", restored);
    return matched;
}

static bool test_reset_pin_and_interrupt_idle(void)
{
    if (write_u8(REG_S0_MR, W5500_SOCKET0_REG_BLOCK, W5500_UDP_MODE) != ESP_OK) {
        ESP_LOGE(TAG, "FAIL: prepare socket register for RESET test");
        return false;
    }
    uint8_t mode = 0;
    if (read_u8(REG_S0_MR, W5500_SOCKET0_REG_BLOCK, &mode) != ESP_OK ||
        mode != W5500_UDP_MODE) {
        ESP_LOGE(TAG, "FAIL: socket register pre-reset check");
        return false;
    }
    if (pulse_hardware_reset() != ESP_OK) {
        ESP_LOGE(TAG, "FAIL: cannot pulse GPIO%d RESET", W5500_PIN_RESET);
        return false;
    }
    uint8_t version = 0;
    if (read_u8(REG_VERSIONR, W5500_COMMON_BLOCK, &version) != ESP_OK ||
        version != W5500_VERSION) {
        ESP_LOGE(TAG, "FAIL: W5500 did not respond after hardware RESET");
        return false;
    }
    if (read_u8(REG_S0_MR, W5500_SOCKET0_REG_BLOCK, &mode) != ESP_OK ||
        mode != 0) {
        ESP_LOGE(TAG, "FAIL: socket register did not reset; check GPIO4 -> RSTn");
        return false;
    }
    ESP_LOGI(TAG, "PASS: GPIO%d reset pin resets the W5500",
             W5500_PIN_RESET);
    const int int_level = gpio_get_level(W5500_PIN_INT);
    if (int_level != 1) {
        ESP_LOGE(TAG, "FAIL: INT is active at idle (GPIO%d=%d)",
                 W5500_PIN_INT, int_level);
        return false;
    }
    ESP_LOGI(TAG, "PASS: INT idle level is HIGH on GPIO%d",
             W5500_PIN_INT);
    return true;
}

static bool report_phy_link(void)
{
    uint8_t phy = 0;
    if (read_u8(REG_PHYCFGR, W5500_COMMON_BLOCK, &phy) != ESP_OK) {
        ESP_LOGE(TAG, "FAIL: cannot read PHYCFGR");
        return false;
    }
    const bool link_up = (phy & 0x01U) != 0;
    ESP_LOGI(TAG, "PHYCFGR=0x%02X; physical link=%s",
             phy, link_up ? "UP" : "DOWN");
    if (!link_up) {
        ESP_LOGI(TAG, "Expected without an Ethernet cable; PHY link is not a chip-failure verdict.");
    }
    return true;
}

void app_main(void)
{
    ESP_LOGI(TAG, "W5500 cable-free diagnostic firmware");
    ESP_LOGI(TAG, "Tests VERSIONR, SPI register write/read, hardware RESET and INT idle.");
    ESP_ERROR_CHECK(setup_pins_and_spi());
    ESP_ERROR_CHECK(pulse_hardware_reset());

    const bool version_ok = test_version_register();
    const bool spi_ok = version_ok && test_spi_register_round_trip();
    const bool reset_ok = spi_ok && test_reset_pin_and_interrupt_idle();
    const bool phy_ok = reset_ok && report_phy_link();
    if (version_ok && spi_ok && reset_ok && phy_ok) {
        ESP_LOGI(TAG, "===== DIAGNOSTIC RESULT: PASS =====");
        ESP_LOGI(TAG, "SPI, W5500 identity, reset and idle INT level checks passed.");
        ESP_LOGW(TAG, "INT active transition and Ethernet data transfer are not proven without a link event/cable.");
    } else {
        ESP_LOGE(TAG, "===== DIAGNOSTIC RESULT: FAIL =====");
        ESP_LOGE(TAG, "Check module power/logic voltage, GND, SPI wiring, CS and RESET.");
    }
    for (;;) {
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}

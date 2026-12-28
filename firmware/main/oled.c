#include "oled.h"

#include <stdbool.h>
#include <stddef.h>
#include <string.h>

#include "board.h"
#include "driver/i2c_master.h"
#include "esp_log.h"
#include "esp_timer.h"

#define OLED_I2C_ADDRESS_1 0x3C
#define OLED_I2C_ADDRESS_2 0x3D
#define OLED_I2C_FREQUENCY_HZ 400000

static const char *TAG = "busspy_oled";
static i2c_master_bus_handle_t s_bus;
static i2c_master_dev_handle_t s_panel;
static uint8_t s_framebuffer[OLED_WIDTH * OLED_PAGES];
/* What the panel is known to show. A page is only rewritten when it differs,
 * so a status refresh writes the two or three pages its text touches instead
 * of all eight. */
static uint8_t s_shadow[OLED_WIDTH * OLED_PAGES];
static bool s_shadow_valid;
static uint8_t s_last_pages;
static uint32_t s_last_flush_us;

static const uint8_t *font_glyph(char character)
{
    static const uint8_t uppercase[][5] = {
        {0x7e, 0x11, 0x11, 0x11, 0x7e}, /* A */
        {0x7f, 0x49, 0x49, 0x49, 0x36}, /* B */
        {0x3e, 0x41, 0x41, 0x41, 0x22}, /* C */
        {0x7f, 0x41, 0x41, 0x22, 0x1c}, /* D */
        {0x7f, 0x49, 0x49, 0x49, 0x41}, /* E */
        {0x7f, 0x09, 0x09, 0x09, 0x01}, /* F */
        {0x3e, 0x41, 0x49, 0x49, 0x7a}, /* G */
        {0x7f, 0x08, 0x08, 0x08, 0x7f}, /* H */
        {0x00, 0x41, 0x7f, 0x41, 0x00}, /* I */
        {0x20, 0x40, 0x41, 0x3f, 0x01}, /* J */
        {0x7f, 0x08, 0x14, 0x22, 0x41}, /* K */
        {0x7f, 0x40, 0x40, 0x40, 0x40}, /* L */
        {0x7f, 0x02, 0x0c, 0x02, 0x7f}, /* M */
        {0x7f, 0x04, 0x08, 0x10, 0x7f}, /* N */
        {0x3e, 0x41, 0x41, 0x41, 0x3e}, /* O */
        {0x7f, 0x09, 0x09, 0x09, 0x06}, /* P */
        {0x3e, 0x41, 0x51, 0x21, 0x5e}, /* Q */
        {0x7f, 0x09, 0x19, 0x29, 0x46}, /* R */
        {0x46, 0x49, 0x49, 0x49, 0x31}, /* S */
        {0x01, 0x01, 0x7f, 0x01, 0x01}, /* T */
        {0x3f, 0x40, 0x40, 0x40, 0x3f}, /* U */
        {0x1f, 0x20, 0x40, 0x20, 0x1f}, /* V */
        {0x3f, 0x40, 0x38, 0x40, 0x3f}, /* W */
        {0x63, 0x14, 0x08, 0x14, 0x63}, /* X */
        {0x07, 0x08, 0x70, 0x08, 0x07}, /* Y */
        {0x61, 0x51, 0x49, 0x45, 0x43}, /* Z */
    };
    /*
     * 5x7 column-major font: glyph[column] bit0 = top row, bit6 = row 7.
     * Digits must use the same bit order as letters; the old table was
     * reversed and showed numbers upside down (5 looked like 2).
     */
    static const uint8_t digits[][5] = {
        {0x3e, 0x51, 0x49, 0x45, 0x3e}, /* 0 */
        {0x00, 0x42, 0x7f, 0x40, 0x00}, /* 1 */
        {0x62, 0x51, 0x49, 0x45, 0x42}, /* 2 */
        {0x22, 0x41, 0x49, 0x49, 0x36}, /* 3 */
        {0x18, 0x14, 0x12, 0x7f, 0x10}, /* 4 */
        {0x27, 0x45, 0x45, 0x45, 0x39}, /* 5 */
        {0x3c, 0x4a, 0x49, 0x49, 0x30}, /* 6 */
        {0x01, 0x71, 0x09, 0x05, 0x03}, /* 7 */
        {0x36, 0x49, 0x49, 0x49, 0x36}, /* 8 */
        {0x06, 0x49, 0x49, 0x29, 0x1e}, /* 9 */
    };
    static const uint8_t lowercase[][5] = {
        {0x20, 0x54, 0x54, 0x54, 0x78}, /* a */
        {0x7f, 0x48, 0x44, 0x44, 0x38}, /* b */
        {0x38, 0x44, 0x44, 0x44, 0x20}, /* c */
        {0x38, 0x44, 0x44, 0x48, 0x7f}, /* d */
        {0x38, 0x54, 0x54, 0x54, 0x18}, /* e */
        {0x08, 0x7e, 0x09, 0x01, 0x02}, /* f */
        {0x0c, 0x52, 0x52, 0x52, 0x3e}, /* g */
        {0x7f, 0x08, 0x04, 0x04, 0x78}, /* h */
        {0x00, 0x44, 0x7d, 0x40, 0x00}, /* i */
        {0x20, 0x40, 0x44, 0x3d, 0x00}, /* j */
        {0x7f, 0x10, 0x28, 0x44, 0x00}, /* k */
        {0x00, 0x41, 0x7f, 0x40, 0x00}, /* l */
        {0x7c, 0x04, 0x18, 0x04, 0x78}, /* m */
        {0x7c, 0x08, 0x04, 0x04, 0x78}, /* n */
        {0x38, 0x44, 0x44, 0x44, 0x38}, /* o */
        {0x7c, 0x14, 0x14, 0x14, 0x08}, /* p */
        {0x08, 0x14, 0x14, 0x18, 0x7c}, /* q */
        {0x7c, 0x08, 0x04, 0x04, 0x08}, /* r */
        {0x48, 0x54, 0x54, 0x54, 0x20}, /* s */
        {0x04, 0x3f, 0x44, 0x40, 0x20}, /* t */
        {0x3c, 0x40, 0x40, 0x20, 0x7c}, /* u */
        {0x1c, 0x20, 0x40, 0x20, 0x1c}, /* v */
        {0x3c, 0x40, 0x30, 0x40, 0x3c}, /* w */
        {0x44, 0x28, 0x10, 0x28, 0x44}, /* x */
        {0x0c, 0x50, 0x50, 0x50, 0x3c}, /* y */
        {0x44, 0x64, 0x54, 0x4c, 0x44}, /* z */
    };
    static const uint8_t colon[5] = {0x00, 0x36, 0x36, 0x00, 0x00};
    static const uint8_t dash[5] = {0x08, 0x08, 0x08, 0x08, 0x08};
    static const uint8_t dot[5] = {0x00, 0x60, 0x60, 0x00, 0x00};

    if (character >= 'a' && character <= 'z') {
        return lowercase[character - 'a'];
    }
    if (character >= 'A' && character <= 'Z') {
        return uppercase[character - 'A'];
    }
    if (character >= '0' && character <= '9') {
        return digits[character - '0'];
    }
    switch (character) {
    case ':':
        return colon;
    case '-':
        return dash;
    case '.':
        return dot;
    default:
        return NULL;
    }
}

static void set_pixel(int x, int y)
{
    if (x >= 0 && x < OLED_WIDTH && y >= 0 && y < OLED_HEIGHT) {
        s_framebuffer[(y / 8) * OLED_WIDTH + x] |= (uint8_t)(1U << (y % 8));
    }
}

static void draw_char(char character, int x, int y)
{
    const uint8_t *glyph = font_glyph(character);
    if (glyph == NULL) {
        return;
    }
    for (int column = 0; column < 5; column++) {
        for (int row = 0; row < 7; row++) {
            if ((glyph[column] & (1U << row)) != 0) {
                set_pixel(x + column, y + row);
            }
        }
    }
}

void oled_draw_text(const char *text, int x, int y)
{
    while (*text != '\0') {
        draw_char(*text, x, y);
        x += 6;
        text++;
    }
}

void oled_draw_text_right(const char *text, int right_x, int y)
{
    const int width = (int)strlen(text) * 6;
    oled_draw_text(text, right_x - width, y);
}

void oled_set_pixel(int x, int y, bool on)
{
    if (x < 0 || x >= OLED_WIDTH || y < 0 || y >= OLED_HEIGHT) {
        return;
    }
    uint8_t *byte = &s_framebuffer[(y / 8) * OLED_WIDTH + x];
    if (on) {
        *byte |= (uint8_t)(1U << (y % 8));
    } else {
        *byte &= (uint8_t)~(1U << (y % 8));
    }
}

void oled_draw_line(int x0, int y0, int x1, int y1)
{
    const int dx = x1 > x0 ? x1 - x0 : x0 - x1;
    const int dy = y1 > y0 ? y1 - y0 : y0 - y1;
    const int sx = x0 < x1 ? 1 : -1;
    const int sy = y0 < y1 ? 1 : -1;
    int error = dx - dy;
    while (true) {
        oled_set_pixel(x0, y0, true);
        if (x0 == x1 && y0 == y1) {
            break;
        }
        const int doubled = error * 2;
        if (doubled > -dy) {
            error -= dy;
            x0 += sx;
        }
        if (doubled < dx) {
            error += dx;
            y0 += sy;
        }
    }
}

static esp_err_t send_command(uint8_t command)
{
    const uint8_t packet[] = {0x00, command};
    return i2c_master_transmit(s_panel, packet, sizeof(packet), -1);
}

esp_err_t oled_flush(void)
{
    uint8_t packet[OLED_WIDTH + 1];
    packet[0] = 0x40;
    const int64_t start_us = esp_timer_get_time();
    /* Until the panel has been written end to end we cannot know what it
     * shows, so the first flush after init or a fill sends every page. */
    const bool full = !s_shadow_valid;
    uint8_t written = 0;

    for (uint8_t page = 0; page < OLED_PAGES; page++) {
        uint8_t *page_buffer = &s_framebuffer[page * OLED_WIDTH];
        uint8_t *page_shadow = &s_shadow[page * OLED_WIDTH];
        if (!full && memcmp(page_buffer, page_shadow, OLED_WIDTH) == 0) {
            continue;
        }
        esp_err_t err = send_command((uint8_t)(0xB0 | page));
        if (err != ESP_OK) {
            return err;
        }
        if ((err = send_command(0x00)) != ESP_OK ||
            (err = send_command(0x10)) != ESP_OK) {
            return err;
        }
        memcpy(&packet[1], page_buffer, OLED_WIDTH);
        err = i2c_master_transmit(s_panel, packet, sizeof(packet), -1);
        if (err != ESP_OK) {
            return err;
        }
        memcpy(page_shadow, page_buffer, OLED_WIDTH);
        written++;
    }
    s_shadow_valid = true;
    s_last_pages = written;
    s_last_flush_us = (uint32_t)(esp_timer_get_time() - start_us);
    return ESP_OK;
}

uint8_t oled_last_pages(void)
{
    return s_last_pages;
}

uint32_t oled_last_flush_us(void)
{
    return s_last_flush_us;
}

esp_err_t oled_set_contrast(uint8_t value)
{
    if (s_panel == NULL) {
        return ESP_ERR_INVALID_STATE;
    }
    esp_err_t err = send_command(0x81);
    if (err != ESP_OK) {
        return err;
    }
    return send_command(value & 0x7F);
}

void oled_clear_buffer(void)
{
    memset(s_framebuffer, 0, sizeof(s_framebuffer));
}

esp_err_t oled_fill(uint8_t pattern)
{
    memset(s_framebuffer, pattern, sizeof(s_framebuffer));
    /* The panel may still hold an image this firmware never wrote, so a fill
     * has to overwrite every page even where the shadow claims a match. */
    s_shadow_valid = false;
    return oled_flush();
}

esp_err_t oled_init(void)
{
    if (s_panel != NULL) {
        return ESP_OK;
    }

    const i2c_master_bus_config_t bus_config = {
        .i2c_port = I2C_NUM_0,
        .sda_io_num = BOARD_OLED_SDA_GPIO,
        .scl_io_num = BOARD_OLED_SCL_GPIO,
        .clk_source = I2C_CLK_SRC_DEFAULT,
        .glitch_ignore_cnt = 7,
        .flags.enable_internal_pullup = true,
    };
    esp_err_t err = i2c_new_master_bus(&bus_config, &s_bus);
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "Could not initialize OLED I2C bus: %s",
                 esp_err_to_name(err));
        return err;
    }

    uint8_t address = 0;
    if (i2c_master_probe(s_bus, OLED_I2C_ADDRESS_1, 100) == ESP_OK) {
        address = OLED_I2C_ADDRESS_1;
    } else if (i2c_master_probe(s_bus, OLED_I2C_ADDRESS_2, 100) == ESP_OK) {
        address = OLED_I2C_ADDRESS_2;
    }
    if (address == 0) {
        ESP_LOGI(TAG, "OLED not found at I2C address 0x3C or 0x3D");
        i2c_del_master_bus(s_bus);
        s_bus = NULL;
        return ESP_ERR_NOT_FOUND;
    }

    const i2c_device_config_t device_config = {
        .dev_addr_length = I2C_ADDR_BIT_LEN_7,
        .device_address = address,
        .scl_speed_hz = OLED_I2C_FREQUENCY_HZ,
    };
    err = i2c_master_bus_add_device(s_bus, &device_config, &s_panel);
    if (err != ESP_OK) {
        ESP_LOGE(TAG, "Could not add OLED to I2C bus: %s",
                 esp_err_to_name(err));
        i2c_del_master_bus(s_bus);
        s_bus = NULL;
        return err;
    }

    static const uint8_t init_commands[] = {
        0xAE, 0xD5, 0x80, 0xA8, 0x3F, 0xD3, 0x00, 0x40, 0x8D, 0x14,
        0x20, 0x02, 0xA1, 0xC8, 0xDA, 0x12, 0x81, 0x7F, 0xD9, 0xF1,
        0xDB, 0x40, 0xA4, 0xA6, 0x2E, 0xAF,
    };
    for (size_t i = 0; i < sizeof(init_commands); i++) {
        err = send_command(init_commands[i]);
        if (err != ESP_OK) {
            ESP_LOGE(TAG, "OLED init command 0x%02X failed: %s",
                     init_commands[i], esp_err_to_name(err));
            return err;
        }
    }

    ESP_LOGI(TAG, "OLED detected at I2C address 0x%02X", address);
    s_shadow_valid = false;
    return ESP_OK;
}

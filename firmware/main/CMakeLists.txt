idf_component_register(
    SRCS "main.c" "oled.c" "mcp2518fd.c" "bstp_link.c" "usb_link.c"
         "clock_sync.c" "clock_ref.c" "rgb_status.c" "wifi_portal.c"
    INCLUDE_DIRS "."
    REQUIRES esp_driver_i2c esp_driver_spi esp_driver_gpio esp_driver_uart
            esp_driver_pcnt esp_app_format esp_timer nvs_flash esp_common
            freertos esp_tinyusb esp_wifi esp_event esp_http_server esp_netif
            led_strip
)

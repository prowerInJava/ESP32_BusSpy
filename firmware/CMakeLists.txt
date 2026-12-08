cmake_minimum_required(VERSION 3.16)

file(READ "${CMAKE_CURRENT_LIST_DIR}/VERSION" BUSSPY_FIRMWARE_VERSION)
string(STRIP "${BUSSPY_FIRMWARE_VERSION}" BUSSPY_FIRMWARE_VERSION)
set(PROJECT_VER "${BUSSPY_FIRMWARE_VERSION}")
# Re-run CMake when VERSION changes, otherwise idf.py build keeps the old
# version string baked into the app descriptor.
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS
             "${CMAKE_CURRENT_LIST_DIR}/VERSION")

include($ENV{IDF_PATH}/tools/cmake/project.cmake)
project(busspy)

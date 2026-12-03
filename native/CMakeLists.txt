cmake_minimum_required(VERSION 3.22)
project(busspy_db LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

add_library(busspy_db SHARED
    src/capi.cpp
    src/dbc_parser.cpp
    src/xml_reader.cpp
    src/arxml_parser.cpp
)
target_include_directories(busspy_db PUBLIC include PRIVATE src)
target_compile_definitions(busspy_db PRIVATE BUSSPY_DB_BUILD)
set_target_properties(busspy_db PROPERTIES
    CXX_VISIBILITY_PRESET hidden
    VISIBILITY_INLINES_HIDDEN ON
    POSITION_INDEPENDENT_CODE ON
)
if(MSVC)
    target_compile_options(busspy_db PRIVATE /W4 /EHsc)
    set_property(TARGET busspy_db PROPERTY
        MSVC_RUNTIME_LIBRARY "MultiThreaded")
else()
    target_compile_options(busspy_db PRIVATE -Wall -Wextra -Wpedantic)
endif()

option(BUSSPY_BUILD_TESTS "Build native self tests" ON)
if(BUSSPY_BUILD_TESTS)
    enable_testing()
    add_executable(busspy_native_selftest tests/native_selftest.cpp)
    target_link_libraries(busspy_native_selftest PRIVATE busspy_db)
    add_test(NAME busspy_native_selftest COMMAND busspy_native_selftest
             ${CMAKE_SOURCE_DIR}/fixtures/test.dbc
             ${CMAKE_SOURCE_DIR}/fixtures/mini.arxml)
endif()

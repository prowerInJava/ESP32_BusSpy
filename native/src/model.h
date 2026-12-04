#pragma once

#include <cstdint>
#include <map>
#include <string>
#include <unordered_map>
#include <vector>

namespace busspy {

enum class ValueKind : uint32_t { Absent = 0, Integer = 1, Float = 2 };

struct Signal {
    std::string name;
    std::string unit;
    std::string comment;
    uint32_t start_bit = 0;
    uint32_t length = 0;
    bool little_endian = true;
    bool is_signed = false;
    bool is_float = false;
    bool is_double = false;
    bool is_multiplexer = false;
    bool is_multiplexed = false;
    int32_t mux_value = 0;
    std::vector<std::pair<int32_t, int32_t>> mux_ranges;
    double factor = 1.0;
    double offset = 0.0;
    bool has_minimum = false;
    bool has_maximum = false;
    double minimum = 0.0;
    double maximum = 0.0;
    std::map<int64_t, std::string> choices;
};

struct Message {
    std::string name;
    uint32_t frame_id = 0;
    bool extended = false;
    uint32_t length = 8;
    bool is_fd = false;
    std::string sender;
    std::vector<std::string> receivers;
    double cycle_ms = 0.0;
    bool has_cycle = false;
    std::vector<Signal> signals;
};

struct Database {
    std::vector<Message> messages;
    std::unordered_map<std::string, uint32_t> by_name;
    std::vector<std::string> warnings;
};

struct ArxmlFrame {
    std::string name;
    std::string channel;
    uint32_t frame_id = 0;
    bool extended = false;
    uint32_t length = 0;
    bool is_fd = false;
    std::string direction;  // "tx" / "rx"
    std::string sender;
    std::vector<std::string> receivers;
};

struct ArxmlNetwork {
    std::string ecu;
    std::vector<std::string> channels;
    std::vector<std::string> nodes;
    std::vector<ArxmlFrame> frames;
};

}  // namespace busspy

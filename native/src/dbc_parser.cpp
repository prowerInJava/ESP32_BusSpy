#include "dbc_parser.h"

#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <limits>
#include <sstream>
#include <unordered_map>

namespace busspy {
namespace {

std::string trim(const std::string &value) {
    size_t begin = 0;
    while (begin < value.size() &&
           std::isspace(static_cast<unsigned char>(value[begin]))) {
        begin++;
    }
    size_t end = value.size();
    while (end > begin &&
           std::isspace(static_cast<unsigned char>(value[end - 1]))) {
        end--;
    }
    return value.substr(begin, end - begin);
}

bool starts_with(const std::string &value, const char *prefix) {
    return value.rfind(prefix, 0) == 0;
}

std::vector<std::string> split_ws(const std::string &value) {
    std::vector<std::string> out;
    std::istringstream stream(value);
    std::string part;
    while (stream >> part) {
        out.push_back(part);
    }
    return out;
}


bool parse_u32(const std::string &text, uint32_t *out) {
    if (text.empty()) return false;
    char *end = nullptr;
    unsigned long long value = std::strtoull(text.c_str(), &end, 0);
    if (!end || *end != '\0') return false;
    *out = static_cast<uint32_t>(value);
    return true;
}

bool parse_i64(const std::string &text, int64_t *out) {
    if (text.empty()) return false;
    char *end = nullptr;
    long long value = std::strtoll(text.c_str(), &end, 0);
    if (!end || *end != '\0') return false;
    *out = value;
    return true;
}

bool parse_double(const std::string &text, double *out) {
    if (text.empty()) return false;
    char *end = nullptr;
    double value = std::strtod(text.c_str(), &end);
    if (!end || *end != '\0') return false;
    *out = value;
    return true;
}

std::vector<std::string> split(const std::string &value, char separator) {
    std::vector<std::string> out;
    std::string part;
    for (char ch : value) {
        if (ch == separator) {
            out.push_back(part);
            part.clear();
        } else {
            part.push_back(ch);
        }
    }
    out.push_back(part);
    return out;
}

bool is_integral(double value) {
    return std::isfinite(value) && std::floor(value) == value;
}

uint32_t sequential_start(const Signal &signal) {
    if (signal.little_endian) return signal.start_bit;
    return 8u * (signal.start_bit / 8u) + (7u - (signal.start_bit % 8u));
}

bool signal_fits(const Signal &signal, uint32_t available_bits) {
    const uint32_t start = sequential_start(signal);
    return start + signal.length <= available_bits && signal.length > 0 &&
           signal.length <= 64;
}

int64_t raw_from_bits(const Signal &signal, const uint8_t *data,
                      uint32_t data_len) {
    const uint32_t start = sequential_start(signal);
    uint64_t raw = 0;
    for (uint32_t i = 0; i < signal.length; i++) {
        const uint32_t bit = start + i;
        const uint32_t byte_index = bit / 8u;
        const uint32_t bit_index = signal.little_endian ? (bit % 8u)
                                                        : (7u - (bit % 8u));
        const uint8_t byte = byte_index < data_len ? data[byte_index] : 0xFF;
        if ((byte >> bit_index) & 1u) {
            const uint32_t target = signal.little_endian
                                        ? i
                                        : (signal.length - 1u - i);
            raw |= (1ull << target);
        }
    }
    int64_t value = static_cast<int64_t>(raw);
    if (signal.is_signed && signal.length < 64 &&
        (raw & (1ull << (signal.length - 1)))) {
        value -= (1ll << signal.length);
    }
    return value;
}

void bits_from_raw(const Signal &signal, uint64_t raw, uint8_t *data) {
    const uint32_t start = sequential_start(signal);
    for (uint32_t i = 0; i < signal.length; i++) {
        const uint32_t bit = start + i;
        const uint32_t byte_index = bit / 8u;
        const uint32_t bit_index = signal.little_endian ? (bit % 8u)
                                                        : (7u - (bit % 8u));
        const uint32_t source = signal.little_endian
                                    ? i
                                    : (signal.length - 1u - i);
        if ((raw >> source) & 1ull) {
            data[byte_index] |= static_cast<uint8_t>(1u << bit_index);
        } else {
            data[byte_index] &= static_cast<uint8_t>(~(1u << bit_index));
        }
    }
}

bool mux_allows(const Signal &signal, int64_t selector) {
    if (!signal.is_multiplexed) return true;
    if (!signal.mux_ranges.empty()) {
        for (const auto &range : signal.mux_ranges) {
            if (selector >= range.first && selector <= range.second) {
                return true;
            }
        }
        return false;
    }
    return selector == signal.mux_value;
}

}  // namespace

bool parse_dbc_file(const std::string &path, Database *db, std::string *error) {
    std::ifstream input(path, std::ios::binary);
    if (!input) {
        if (error) *error = "cannot open DBC: " + path;
        return false;
    }
    std::string line;
    Message *current = nullptr;
    std::unordered_map<std::string, std::map<int64_t, std::string>> tables;
    struct PendingMux {
        uint32_t id;
        std::string signal;
        std::string muxer;
        std::vector<std::pair<int32_t, int32_t>> ranges;
    };
    std::vector<PendingMux> pending_mux;
    uint32_t line_no = 0;

    auto message_by_raw_id = [db](uint32_t raw_id) -> Message * {
        const uint32_t id = raw_id & 0x1FFFFFFFu;
        const bool extended = (raw_id & 0x80000000u) != 0;
        for (auto &message : db->messages) {
            if (message.frame_id == id && message.extended == extended) {
                return &message;
            }
        }
        return nullptr;
    };
    auto find_signal = [](Message *message, const std::string &name) -> Signal * {
        if (message == nullptr) return nullptr;
        for (auto &signal : message->signals) {
            if (signal.name == name) return &signal;
        }
        return nullptr;
    };

    while (std::getline(input, line)) {
        line_no++;
        if (line_no == 1 && line.size() >= 3 &&
            static_cast<unsigned char>(line[0]) == 0xEF &&
            static_cast<unsigned char>(line[1]) == 0xBB &&
            static_cast<unsigned char>(line[2]) == 0xBF) {
            line.erase(0, 3);
        }
        line = trim(line);
        if (line.empty()) continue;

        if (starts_with(line, "BO_ ")) {
            std::istringstream stream(line.substr(4));
            std::string raw_id_text, name, colon, sender;
            uint32_t length = 0;
            if (!(stream >> raw_id_text >> name >> length)) {
                db->warnings.push_back("line " + std::to_string(line_no) +
                                       ": malformed BO_");
                continue;
            }
            if (!name.empty() && name.back() == ':') name.pop_back();
            stream >> sender;
            uint32_t raw_id = 0;
            if (!parse_u32(raw_id_text, &raw_id)) continue;
            Message message;
            message.frame_id = raw_id & 0x1FFFFFFFu;
            message.extended = (raw_id & 0x80000000u) != 0;
            message.name = name;
            message.length = std::min<uint32_t>(length, 64u);
            message.is_fd = length > 8;
            message.sender = sender;
            db->messages.push_back(std::move(message));
            current = &db->messages.back();
            db->by_name[current->name] =
                static_cast<uint32_t>(db->messages.size() - 1);
        } else if (starts_with(line, "SG_ ") && current != nullptr) {
            const size_t colon = line.find(':');
            if (colon == std::string::npos) continue;
            const std::string head = trim(line.substr(3, colon - 3));
            std::vector<std::string> head_parts = split_ws(head);
            if (head_parts.empty()) continue;
            Signal signal;
            signal.name = head_parts[0];
            for (size_t i = 1; i < head_parts.size(); i++) {
                const std::string &token = head_parts[i];
                if (token == "M") {
                    signal.is_multiplexer = true;
                } else if (!token.empty() && (token[0] == 'm' || token[0] == 'M')) {
                    std::string number = token.substr(1);
                    if (!number.empty() && number.back() == 'M') {
                        number.pop_back();
                        signal.is_multiplexer = true;
                    }
                    int64_t mux = 0;
                    if (parse_i64(number, &mux)) {
                        signal.is_multiplexed = true;
                        signal.mux_value = static_cast<int32_t>(mux);
                    }
                }
            }

            std::string body = trim(line.substr(colon + 1));
            const size_t order_at = body.find('@');
            const size_t pipe = body.find('|');
            const size_t paren = body.find('(');
            const size_t bracket = body.find('[');
            const size_t quote = body.find('"');
            if (pipe == std::string::npos || order_at == std::string::npos ||
                paren == std::string::npos) {
                db->warnings.push_back("line " + std::to_string(line_no) +
                                       ": malformed SG_");
                continue;
            }
            uint32_t start = 0, length = 0;
            if (!parse_u32(trim(body.substr(0, pipe)), &start) ||
                !parse_u32(trim(body.substr(pipe + 1,
                                            order_at - pipe - 1)), &length)) {
                continue;
            }
            signal.start_bit = start;
            signal.length = length;
            signal.little_endian = order_at + 1 < body.size() &&
                                   body[order_at + 1] == '1';
            const size_t plus_minus = body.find_first_of("+-", order_at);
            if (plus_minus != std::string::npos &&
                body[plus_minus] == '-') {
                signal.is_signed = true;
            }
            const size_t close_paren = body.find(')', paren);
            if (close_paren != std::string::npos) {
                std::string numbers = body.substr(paren + 1,
                                                  close_paren - paren - 1);
                auto comma = numbers.find(',');
                if (comma != std::string::npos) {
                    parse_double(trim(numbers.substr(0, comma)), &signal.factor);
                    parse_double(trim(numbers.substr(comma + 1)), &signal.offset);
                }
            }
            if (bracket != std::string::npos) {
                const size_t close = body.find(']', bracket);
                if (close != std::string::npos) {
                    std::string numbers = body.substr(bracket + 1,
                                                      close - bracket - 1);
                    auto bar = numbers.find('|');
                    if (bar != std::string::npos) {
                        signal.has_minimum = parse_double(
                            trim(numbers.substr(0, bar)), &signal.minimum);
                        signal.has_maximum = parse_double(
                            trim(numbers.substr(bar + 1)), &signal.maximum);
                        if (signal.has_minimum && signal.has_maximum &&
                            signal.minimum == 0.0 && signal.maximum == 0.0) {
                            // cantools treats [0|0] as "no range specified".
                            signal.has_minimum = false;
                            signal.has_maximum = false;
                        }
                    }
                }
            }
            if (quote != std::string::npos) {
                const size_t close = body.find('"', quote + 1);
                if (close != std::string::npos) {
                    signal.unit = body.substr(quote + 1, close - quote - 1);
                    std::string receivers = trim(body.substr(close + 1));
                    for (const auto &receiver : split(receivers, ',')) {
                        std::string name = trim(receiver);
                        if (!name.empty()) current->receivers.push_back(name);
                    }
                }
            }
            if (signal.length > 0 && signal.length <= 512) {
                current->signals.push_back(std::move(signal));
            }
        } else if (starts_with(line, "SG_MUL_VAL_")) {
            std::string text = line.substr(std::strlen("SG_MUL_VAL_"));
            text = trim(text);
            auto parts = split_ws(text);
            if (parts.size() >= 3) {
                PendingMux item;
                uint32_t raw = 0;
                parse_u32(parts[0], &raw);
                item.id = raw;
                item.signal = parts[1];
                item.muxer = parts[2];
                std::string ranges = text;
                auto signal_pos = ranges.find(item.signal);
                if (signal_pos != std::string::npos) {
                    auto mux_pos = ranges.find(item.muxer, signal_pos);
                    if (mux_pos != std::string::npos) {
                        ranges = ranges.substr(mux_pos + item.muxer.size());
                    }
                }
                for (const auto &range : split(ranges, ',')) {
                    std::string value = trim(range);
                    if (value.empty()) continue;
                    auto dash = value.find('-');
                    if (dash == std::string::npos) {
                        int64_t one = 0;
                        if (parse_i64(value, &one)) {
                            item.ranges.emplace_back(static_cast<int32_t>(one),
                                                     static_cast<int32_t>(one));
                        }
                    } else {
                        int64_t lo = 0, hi = 0;
                        if (parse_i64(trim(value.substr(0, dash)), &lo) &&
                            parse_i64(trim(value.substr(dash + 1)), &hi)) {
                            item.ranges.emplace_back(static_cast<int32_t>(lo),
                                                     static_cast<int32_t>(hi));
                        }
                    }
                }
                pending_mux.push_back(std::move(item));
            }
        } else if (starts_with(line, "VAL_TABLE_")) {
            std::string text = trim(line.substr(std::strlen("VAL_TABLE_")));
            auto space = text.find(' ');
            if (space == std::string::npos) continue;
            std::string name = text.substr(0, space);
            text = text.substr(space + 1);
            if (!text.empty() && text.back() == ';') text.pop_back();
            std::map<int64_t, std::string> table;
            std::istringstream stream(text);
            int64_t value = 0;
            while (stream >> value) {
                std::string quoted;
                if (!(stream >> std::ws)) break;
                if (stream.peek() == '"') {
                    std::getline(stream, quoted, '"');
                    std::getline(stream, quoted, '"');
                }
                table[value] = quoted;
            }
            tables[name] = std::move(table);
        } else if (starts_with(line, "VAL_ ")) {
            std::string text = trim(line.substr(4));
            if (!text.empty() && text.back() == ';') text.pop_back();
            auto parts = split_ws(text);
            if (parts.size() < 3) continue;
            uint32_t raw_id = 0;
            parse_u32(parts[0], &raw_id);
            Message *message = message_by_raw_id(raw_id);
            Signal *signal = find_signal(message, parts[1]);
            if (signal == nullptr) continue;
            std::string rest = text;
            auto id_pos = rest.find(parts[0]);
            auto sig_pos = rest.find(parts[1], id_pos + parts[0].size());
            rest = trim(rest.substr(sig_pos + parts[1].size()));
            if (tables.count(rest)) {
                signal->choices = tables[rest];
            } else {
                std::istringstream stream(rest);
                int64_t value = 0;
                while (stream >> value) {
                    std::string label;
                    stream >> std::ws;
                    if (stream.peek() == '"') {
                        std::getline(stream, label, '"');
                        std::getline(stream, label, '"');
                    }
                    signal->choices[value] = label;
                }
            }
        } else if (starts_with(line, "SIG_VALTYPE_")) {
            std::string text = trim(line.substr(std::strlen("SIG_VALTYPE_")));
            auto colon = text.find(':');
            if (colon == std::string::npos) continue;
            auto parts = split_ws(trim(text.substr(0, colon)));
            if (parts.size() < 2) continue;
            uint32_t raw = 0;
            parse_u32(parts[0], &raw);
            Signal *signal = find_signal(message_by_raw_id(raw), parts[1]);
            int64_t type = 0;
            std::string type_text = trim(text.substr(colon + 1));
            if (!type_text.empty() && type_text.back() == ';') {
                type_text.pop_back();
            }
            parse_i64(type_text, &type);
            if (signal != nullptr) {
                signal->is_float = type == 1;
                signal->is_double = type == 2;
            }
        } else if (starts_with(line, "CM_ SG_")) {
            std::string text = trim(line.substr(std::strlen("CM_ SG_")));
            auto parts = split_ws(text);
            if (parts.size() < 2) continue;
            uint32_t raw = 0;
            parse_u32(parts[0], &raw);
            Signal *signal = find_signal(message_by_raw_id(raw), parts[1]);
            auto quote = text.find('"');
            auto close = quote == std::string::npos ? quote : text.find('"', quote + 1);
            if (signal != nullptr && quote != std::string::npos &&
                close != std::string::npos) {
                signal->comment = text.substr(quote + 1, close - quote - 1);
            }
        } else if (starts_with(line, "CM_ BO_")) {
            std::string text = trim(line.substr(std::strlen("CM_ BO_")));
            auto parts = split_ws(text);
            if (parts.empty()) continue;
            uint32_t raw = 0;
            parse_u32(parts[0], &raw);
            Message *message = message_by_raw_id(raw);
            auto quote = text.find('"');
            auto close = quote == std::string::npos ? quote : text.find('"', quote + 1);
            if (message != nullptr && quote != std::string::npos &&
                close != std::string::npos) {
                message->name = message->name;  // comments stored per-message later
            }
        } else if (starts_with(line, "BA_ ")) {
            std::string text = trim(line.substr(4));
            if (starts_with(text, "\"GenMsgCycleTime\" BO_ ")) {
                std::string rest = text.substr(std::strlen("\"GenMsgCycleTime\" BO_ "));
                auto parts = split_ws(rest);
                if (parts.size() >= 2) {
                    uint32_t raw = 0;
                    double cycle = 0;
                    parse_u32(parts[0], &raw);
                    std::string cycle_text = parts[1];
                    if (!cycle_text.empty() && cycle_text.back() == ';') {
                        cycle_text.pop_back();
                    }
                    parse_double(cycle_text, &cycle);
                    Message *message = message_by_raw_id(raw);
                    if (message != nullptr) {
                        message->cycle_ms = cycle;
                        message->has_cycle = true;
                    }
                }
            } else if (starts_with(text, "\"VFrameFormat\" BO_ ")) {
                std::string rest = text.substr(std::strlen("\"VFrameFormat\" BO_ "));
                auto parts = split_ws(rest);
                if (parts.size() >= 2) {
                    uint32_t raw = 0;
                    parse_u32(parts[0], &raw);
                    Message *message = message_by_raw_id(raw);
                    if (message != nullptr &&
                        parts[1].find("CAN_FD") != std::string::npos) {
                        message->is_fd = true;
                    }
                }
            }
        }
    }

    for (const auto &item : pending_mux) {
        Message *message = message_by_raw_id(item.id);
        Signal *signal = find_signal(message, item.signal);
        if (signal != nullptr) {
            signal->is_multiplexed = true;
            signal->mux_ranges = item.ranges;
        }
    }

    if (db->messages.empty()) {
        if (error) *error = "no messages parsed";
        return false;
    }
    for (auto &message : db->messages) {
        if (message.length > 8) message.is_fd = true;
    }
    return true;
}

bool decode_message(const Message &message, const uint8_t *data, uint32_t len,
                    BsValue *out, uint32_t cap, std::string *error) {
    if (out == nullptr || cap < message.signals.size()) {
        if (error) *error = "decode buffer too small";
        return false;
    }
    const uint32_t available = len * 8u;
    int64_t selector = 0;
    bool has_selector = false;

    for (size_t i = 0; i < message.signals.size(); i++) {
        const Signal &signal = message.signals[i];
        out[i].size = sizeof(BsValue);
        out[i].kind = static_cast<uint32_t>(ValueKind::Absent);
        out[i].i64 = 0;
        out[i].f64 = 0.0;
        if (signal.is_multiplexer && signal_fits(signal, available)) {
            selector = raw_from_bits(signal, data, len);
            has_selector = true;
        }
    }

    for (size_t i = 0; i < message.signals.size(); i++) {
        const Signal &signal = message.signals[i];
        if (!signal_fits(signal, available)) continue;
        if (has_selector && !signal.is_multiplexer &&
            !mux_allows(signal, selector)) {
            continue;
        }
        const int64_t raw = raw_from_bits(signal, data, len);
        if (signal.is_float || signal.is_double) {
            double value = 0.0;
            if (signal.is_float && signal.length == 32) {
                uint32_t bits = static_cast<uint32_t>(raw);
                float as_float = 0.0f;
                std::memcpy(&as_float, &bits, sizeof(as_float));
                value = as_float;
            } else if (signal.is_double && signal.length == 64) {
                uint64_t bits = static_cast<uint64_t>(raw);
                double as_double = 0.0;
                std::memcpy(&as_double, &bits, sizeof(as_double));
                value = as_double;
            } else {
                value = static_cast<double>(raw);
            }
            out[i].kind = static_cast<uint32_t>(ValueKind::Float);
            out[i].f64 = value * signal.factor + signal.offset;
        } else if (signal.factor == 1.0 && signal.offset == 0.0 &&
                   is_integral(signal.factor) && is_integral(signal.offset)) {
            out[i].kind = static_cast<uint32_t>(ValueKind::Integer);
            out[i].i64 = raw;
        } else if (is_integral(signal.factor) && is_integral(signal.offset)) {
            const double scaled = static_cast<double>(raw) * signal.factor +
                                  signal.offset;
            out[i].kind = static_cast<uint32_t>(ValueKind::Integer);
            out[i].i64 = static_cast<int64_t>(std::llround(scaled));
        } else {
            out[i].kind = static_cast<uint32_t>(ValueKind::Float);
            out[i].f64 = static_cast<double>(raw) * signal.factor +
                         signal.offset;
        }
    }
    return true;
}

bool encode_message(const Message &message, const BsValue *values,
                    uint32_t count, uint8_t *out, uint32_t cap,
                    uint32_t *out_len, std::string *error) {
    if (out == nullptr || out_len == nullptr || cap < message.length) {
        if (error) *error = "encode buffer too small";
        return false;
    }
    std::memset(out, 0xFF, message.length);  // cantools padding=True
    int64_t selector = 0;
    bool has_selector = false;

    auto value_for = [&](size_t index) -> const BsValue * {
        if (index >= count || index >= message.signals.size()) return nullptr;
        return values[index].kind == 0 ? nullptr : &values[index];
    };

    for (size_t i = 0; i < message.signals.size(); i++) {
        const Signal &signal = message.signals[i];
        if (signal.is_multiplexer) {
            const BsValue *value = value_for(i);
            if (value != nullptr) {
                const double physical = value->kind == 2 ? value->f64
                                                         : static_cast<double>(value->i64);
                const double raw = (physical - signal.offset) / signal.factor;
                selector = static_cast<int64_t>(std::llround(raw));
                has_selector = true;
            }
        }
    }

    for (size_t i = 0; i < message.signals.size(); i++) {
        const Signal &signal = message.signals[i];
        if (has_selector && !signal.is_multiplexer &&
            !mux_allows(signal, selector)) {
            continue;  // inactive multiplexed branch
        }
        const BsValue *value = value_for(i);
        if (value == nullptr) {
            if (error) *error = "missing signal: " + signal.name;
            return false;
        }
        if (signal.length == 0 || signal.length > 64 ||
            sequential_start(signal) + signal.length > message.length * 8u) {
            if (error) *error = "unsupported signal width: " + signal.name;
            return false;
        }
        double physical = value->kind == 2 ? value->f64
                                           : static_cast<double>(value->i64);
        if (signal.is_float || signal.is_double) {
            uint64_t bits = 0;
            if (signal.is_float) {
                float as_float = static_cast<float>(physical);
                uint32_t raw_bits = 0;
                std::memcpy(&raw_bits, &as_float, sizeof(raw_bits));
                bits = raw_bits;
            } else {
                double as_double = physical;
                std::memcpy(&bits, &as_double, sizeof(bits));
            }
            bits_from_raw(signal, bits, out);
            continue;
        }
        int64_t raw;
        if (value->kind == 1 && signal.factor == 1.0 &&
            signal.offset == 0.0) {
            raw = value->i64;  // preserve full 64-bit integer precision
        } else {
            const double raw_double = (physical - signal.offset) / signal.factor;
            raw = static_cast<int64_t>(std::llround(raw_double));
        }
        if (signal.is_signed) {
            const int64_t low = -(1ll << (signal.length - 1));
            const int64_t high = (1ll << (signal.length - 1)) - 1;
            if (raw < low || raw > high) {
                if (error) *error = "signal out of range: " + signal.name;
                return false;
            }
        } else if (signal.length < 64) {
            const uint64_t high = (1ull << signal.length) - 1;
            if (raw < 0 || static_cast<uint64_t>(raw) > high) {
                if (error) *error = "signal out of range: " + signal.name;
                return false;
            }
        }
        bits_from_raw(signal, static_cast<uint64_t>(raw), out);
    }
    *out_len = message.length;
    return true;
}

}  // namespace busspy

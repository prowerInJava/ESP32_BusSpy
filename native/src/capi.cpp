#include "busspy_db.h"

#include <cstdio>
#include <cstring>
#include <exception>
#include <iomanip>
#include <sstream>
#include <string>

#include "arxml_parser.h"
#include "dbc_parser.h"
#include "model.h"

struct bs_db {
    busspy::Database database;
    std::string metadata;
};

namespace {

void set_error(BsError *error, int32_t code, const std::string &message) {
    if (error == nullptr) return;
    error->code = code;
    std::snprintf(error->message, sizeof(error->message), "%s", message.c_str());
}

std::string json_escape(const std::string &value) {
    std::string out;
    out.reserve(value.size() + 8);
    for (unsigned char ch : value) {
        switch (ch) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (ch < 0x20) {
                    char buffer[7];
                    std::snprintf(buffer, sizeof(buffer), "\\u%04x", ch);
                    out += buffer;
                } else {
                    out += static_cast<char>(ch);
                }
        }
    }
    return out;
}

std::string build_metadata(const busspy::Database &database) {
    std::ostringstream out;
    out << std::setprecision(17);
    out << "{\"abi\":" << BS_ABI_VERSION << ",\"format\":\"dbc\",\"messages\":[";
    for (size_t m = 0; m < database.messages.size(); m++) {
        const auto &message = database.messages[m];
        if (m) out << ',';
        out << "{\"index\":" << m
            << ",\"name\":\"" << json_escape(message.name) << "\""
            << ",\"frame_id\":" << message.frame_id
            << ",\"extended\":" << (message.extended ? "true" : "false")
            << ",\"length\":" << message.length
            << ",\"is_fd\":" << (message.is_fd ? "true" : "false")
            << ",\"cycle_ms\":";
        if (message.has_cycle) out << message.cycle_ms;
        else out << "null";
        out << ",\"sender\":\"" << json_escape(message.sender) << "\""
            << ",\"receivers\":[";
        for (size_t r = 0; r < message.receivers.size(); r++) {
            if (r) out << ',';
            out << '"' << json_escape(message.receivers[r]) << '"';
        }
        out << "],\"signals\":[";
        for (size_t s = 0; s < message.signals.size(); s++) {
            const auto &signal = message.signals[s];
            if (s) out << ',';
            out << "{\"name\":\"" << json_escape(signal.name) << "\""
                << ",\"start_bit\":" << signal.start_bit
                << ",\"length\":" << signal.length
                << ",\"little_endian\":" << (signal.little_endian ? "true" : "false")
                << ",\"signed\":" << (signal.is_signed ? "true" : "false")
                << ",\"is_float\":" << (signal.is_float ? "true" : "false")
                << ",\"is_double\":" << (signal.is_double ? "true" : "false")
                << ",\"is_multiplexer\":" << (signal.is_multiplexer ? "true" : "false")
                << ",\"is_multiplexed\":" << (signal.is_multiplexed ? "true" : "false")
                << ",\"mux_value\":" << signal.mux_value
                << ",\"factor\":" << signal.factor
                << ",\"offset\":" << signal.offset
                << ",\"minimum\":";
            if (signal.has_minimum) out << signal.minimum; else out << "null";
            out << ",\"maximum\":";
            if (signal.has_maximum) out << signal.maximum; else out << "null";
            out << ",\"unit\":\"" << json_escape(signal.unit) << "\""
                << ",\"comment\":\"" << json_escape(signal.comment) << "\""
                << ",\"choices\":[";
            size_t choice_index = 0;
            for (const auto &choice : signal.choices) {
                if (choice_index++) out << ',';
                out << "{\"value\":" << choice.first
                    << ",\"text\":\"" << json_escape(choice.second) << "\"}";
            }
            out << "],\"mux_ranges\":[";
            for (size_t r = 0; r < signal.mux_ranges.size(); r++) {
                if (r) out << ',';
                out << '[' << signal.mux_ranges[r].first << ','
                    << signal.mux_ranges[r].second << ']';
            }
            out << "]}";
        }
        out << "]}";
    }
    out << "],\"warnings\":[";
    for (size_t i = 0; i < database.warnings.size(); i++) {
        if (i) out << ',';
        out << '"' << json_escape(database.warnings[i]) << '"';
    }
    out << "]}";
    return out.str();
}

std::string build_arxml_metadata(const busspy::ArxmlNetwork &network) {
    std::ostringstream out;
    out << "{\"abi\":" << BS_ABI_VERSION
        << ",\"format\":\"arxml\",\"ecu\":\"" << json_escape(network.ecu)
        << "\",\"channels\":[";
    for (size_t i = 0; i < network.channels.size(); i++) {
        if (i) out << ',';
        out << '"' << json_escape(network.channels[i]) << '"';
    }
    out << "],\"nodes\":[";
    for (size_t i = 0; i < network.nodes.size(); i++) {
        if (i) out << ',';
        out << '"' << json_escape(network.nodes[i]) << '"';
    }
    out << "],\"frames\":[";
    for (size_t i = 0; i < network.frames.size(); i++) {
        const auto &frame = network.frames[i];
        if (i) out << ',';
        out << "{\"name\":\"" << json_escape(frame.name) << "\""
            << ",\"channel\":\"" << json_escape(frame.channel) << "\""
            << ",\"frame_id\":" << frame.frame_id
            << ",\"extended\":" << (frame.extended ? "true" : "false")
            << ",\"length\":" << frame.length
            << ",\"is_fd\":" << (frame.is_fd ? "true" : "false")
            << ",\"direction\":\"" << frame.direction << "\""
            << ",\"sender\":\"" << json_escape(frame.sender) << "\""
            << ",\"receivers\":[";
        for (size_t r = 0; r < frame.receivers.size(); r++) {
            if (r) out << ',';
            out << '"' << json_escape(frame.receivers[r]) << '"';
        }
        out << "]}";
    }
    out << "]}";
    return out.str();
}

bool ends_with(const std::string &value, const char *suffix) {
    const size_t len = std::strlen(suffix);
    return value.size() >= len &&
           value.compare(value.size() - len, len, suffix) == 0;
}

}  // namespace

extern "C" {

BS_API uint32_t bs_abi_version(void) {
    return BS_ABI_VERSION;
}

BS_API const char *bs_build_info(void) {
    return "busspy_db 0.1 (DBC phase 1)";
}

BS_API int bs_db_load_file(const char *utf8_path, const char *encoding,
                           uint32_t flags, bs_progress_fn progress,
                           void *user, bs_db **out, BsError *error) {
    (void)encoding;
    (void)flags;
    if (utf8_path == nullptr || out == nullptr) {
        set_error(error, BS_E_ARG, "path/out is null");
        return BS_E_ARG;
    }
    *out = nullptr;
    try {
        const std::string path(utf8_path);
        if (ends_with(path, ".arxml") || ends_with(path, ".ARXML")) {
            set_error(error, BS_E_UNSUPPORTED,
                      "ARXML support is phase 2; use cantools for now");
            return BS_E_UNSUPPORTED;
        }
        if (progress) progress(0, 0, 1, user);
        auto *handle = new bs_db();
        std::string parse_error;
        if (!busspy::parse_dbc_file(path, &handle->database, &parse_error)) {
            set_error(error, BS_E_PARSE, parse_error.empty() ? "parse failed"
                                                             : parse_error);
            delete handle;
            return BS_E_PARSE;
        }
        handle->metadata = build_metadata(handle->database);
        if (progress) progress(3, 1, 1, user);
        *out = handle;
        if (error) {
            error->code = BS_OK;
            error->message[0] = '\0';
        }
        return BS_OK;
    } catch (const std::exception &exception) {
        set_error(error, BS_E_UNKNOWN, exception.what());
        return BS_E_UNKNOWN;
    } catch (...) {
        set_error(error, BS_E_UNKNOWN, "unknown native load failure");
        return BS_E_UNKNOWN;
    }
}

BS_API void bs_db_free(bs_db *db) {
    delete db;
}

BS_API int bs_db_dump_json(const bs_db *db, char *buf, size_t cap,
                           size_t *need, BsError *error) {
    if (db == nullptr || need == nullptr) {
        set_error(error, BS_E_ARG, "db/need is null");
        return BS_E_ARG;
    }
    *need = db->metadata.size();
    if (buf == nullptr || cap < *need) {
        set_error(error, BS_E_BUFFER_SMALL, "metadata buffer too small");
        return BS_E_BUFFER_SMALL;
    }
    std::memcpy(buf, db->metadata.data(), db->metadata.size());
    if (cap > *need) buf[*need] = '\0';
    if (error) error->code = BS_OK;
    return BS_OK;
}

BS_API int32_t bs_message_index(const bs_db *db, const char *name) {
    if (db == nullptr || name == nullptr) return -1;
    auto it = db->database.by_name.find(name);
    if (it == db->database.by_name.end()) return -1;
    return static_cast<int32_t>(it->second);
}

BS_API int bs_arxml_scan(const char *utf8_path, char *buf, size_t cap,
                         size_t *need, BsError *error) {
    if (utf8_path == nullptr || need == nullptr) {
        set_error(error, BS_E_ARG, "path/need is null");
        return BS_E_ARG;
    }
    try {
        busspy::ArxmlNetwork network;
        std::string parse_error;
        if (!busspy::parse_arxml_metadata(utf8_path, &network, &parse_error)) {
            set_error(error, BS_E_PARSE, parse_error);
            return BS_E_PARSE;
        }
        const std::string json = build_arxml_metadata(network);
        *need = json.size();
        if (buf == nullptr || cap < *need) {
            set_error(error, BS_E_BUFFER_SMALL, "metadata buffer too small");
            return BS_E_BUFFER_SMALL;
        }
        std::memcpy(buf, json.data(), json.size());
        if (cap > *need) buf[*need] = '\0';
        if (error) error->code = BS_OK;
        return BS_OK;
    } catch (const std::exception &exception) {
        set_error(error, BS_E_UNKNOWN, exception.what());
        return BS_E_UNKNOWN;
    }
}

BS_API int bs_decode(const bs_db *db, uint32_t msg_index,
                     const uint8_t *data, uint32_t len,
                     BsValue *out, uint32_t cap, uint32_t *out_count,
                     BsError *error) {
    if (db == nullptr || out_count == nullptr) {
        set_error(error, BS_E_ARG, "db/out_count is null");
        return BS_E_ARG;
    }
    if (msg_index >= db->database.messages.size()) {
        set_error(error, BS_E_ARG, "message index out of range");
        return BS_E_ARG;
    }
    const auto &message = db->database.messages[msg_index];
    *out_count = static_cast<uint32_t>(message.signals.size());
    if (data == nullptr && len != 0) {
        set_error(error, BS_E_ARG, "data is null");
        return BS_E_ARG;
    }
    std::string decode_error;
    if (!busspy::decode_message(message, data ? data : reinterpret_cast<const uint8_t *>(""),
                                len, out, cap, &decode_error)) {
        set_error(error, BS_E_BUFFER_SMALL, decode_error);
        return BS_E_BUFFER_SMALL;
    }
    if (error) error->code = BS_OK;
    return BS_OK;
}

BS_API int bs_decode_batch(const bs_db *db, uint32_t msg_index,
                            const BsFrameView *frames, uint32_t count,
                            BsValue *out, uint64_t out_stride,
                            uint8_t *frame_status, BsError *error) {
    if (db == nullptr || frames == nullptr || out == nullptr ||
        out_stride == 0 || msg_index >= db->database.messages.size()) {
        set_error(error, BS_E_ARG, "invalid batch decode arguments");
        return BS_E_ARG;
    }
    const auto &message = db->database.messages[msg_index];
    const uint32_t signal_count = static_cast<uint32_t>(message.signals.size());
    for (uint32_t i = 0; i < count; i++) {
        BsValue *slot = out + static_cast<uint64_t>(i) * out_stride;
        std::string decode_error;
        if (!busspy::decode_message(message, frames[i].data, frames[i].len,
                                    slot, signal_count, &decode_error)) {
            if (frame_status) frame_status[i] = 1;
        } else if (frame_status) {
            frame_status[i] = 0;
        }
    }
    if (error) error->code = BS_OK;
    return BS_OK;
}

BS_API int bs_encode(const bs_db *db, uint32_t msg_index,
                     const BsValue *values, uint32_t count,
                     uint8_t *out, uint32_t cap, uint32_t *out_len,
                     BsError *error) {
    if (db == nullptr || out_len == nullptr) {
        set_error(error, BS_E_ARG, "db/out_len is null");
        return BS_E_ARG;
    }
    if (msg_index >= db->database.messages.size()) {
        set_error(error, BS_E_ARG, "message index out of range");
        return BS_E_ARG;
    }
    std::string encode_error;
    if (!busspy::encode_message(db->database.messages[msg_index], values,
                                count, out, cap, out_len, &encode_error)) {
        set_error(error, BS_E_RANGE, encode_error);
        return BS_E_RANGE;
    }
    if (error) error->code = BS_OK;
    return BS_OK;
}

}  // extern "C"

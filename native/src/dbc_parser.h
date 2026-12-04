#pragma once

#include <string>

#include "busspy_db.h"
#include "model.h"

namespace busspy {

// Parse a DBC file. Returns false only when no message could be parsed.
bool parse_dbc_file(const std::string &path, Database *db, std::string *error);

bool decode_message(const Message &message, const uint8_t *data, uint32_t len,
                    BsValue *out, uint32_t cap, std::string *error);
bool encode_message(const Message &message, const BsValue *values,
                    uint32_t count, uint8_t *out, uint32_t cap,
                    uint32_t *out_len, std::string *error);

}  // namespace busspy

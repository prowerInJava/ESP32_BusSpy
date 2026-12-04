#include "xml_reader.h"

#include <cctype>
#include <fstream>

namespace busspy {
namespace {

bool read_file(const std::string &path, std::string *out) {
    std::ifstream input(path, std::ios::binary);
    if (!input) return false;
    input.seekg(0, std::ios::end);
    const std::streamoff size = input.tellg();
    input.seekg(0, std::ios::beg);
    if (size <= 0) {
        out->clear();
        return true;
    }
    out->resize(static_cast<size_t>(size));
    input.read(&(*out)[0], size);
    if (!input) return false;
    if (out->size() >= 3 &&
        static_cast<unsigned char>((*out)[0]) == 0xEF &&
        static_cast<unsigned char>((*out)[1]) == 0xBB &&
        static_cast<unsigned char>((*out)[2]) == 0xBF) {
        out->erase(0, 3);
    }
    return true;
}

std::string strip_prefix(const std::string &name) {
    const size_t colon = name.find(':');
    return colon == std::string::npos ? name : name.substr(colon + 1);
}

int hex_value(char ch) {
    if (ch >= '0' && ch <= '9') return ch - '0';
    if (ch >= 'a' && ch <= 'f') return ch - 'a' + 10;
    if (ch >= 'A' && ch <= 'F') return ch - 'A' + 10;
    return -1;
}

std::string decode_entities(const std::string &text) {
    std::string out;
    out.reserve(text.size());
    for (size_t i = 0; i < text.size();) {
        if (text[i] != '&') {
            out += text[i++];
            continue;
        }
        const size_t end = text.find(';', i + 1);
        if (end == std::string::npos || end - i > 12) {
            out += text[i++];
            continue;
        }
        const std::string entity = text.substr(i + 1, end - i - 1);
        if (entity == "amp") out += '&';
        else if (entity == "lt") out += '<';
        else if (entity == "gt") out += '>';
        else if (entity == "quot") out += '"';
        else if (entity == "apos") out += '\'';
        else if (!entity.empty() && entity[0] == '#') {
            int value = 0;
            bool ok = false;
            if (entity.size() > 2 && (entity[1] == 'x' || entity[1] == 'X')) {
                for (size_t k = 2; k < entity.size(); k++) {
                    const int digit = hex_value(entity[k]);
                    if (digit < 0) { ok = false; break; }
                    value = value * 16 + digit;
                    ok = true;
                }
            } else {
                for (size_t k = 1; k < entity.size(); k++) {
                    if (!std::isdigit(static_cast<unsigned char>(entity[k]))) {
                        ok = false;
                        break;
                    }
                    value = value * 10 + (entity[k] - '0');
                    ok = true;
                }
            }
            if (ok && value > 0) {
                // AUTOSAR names are ASCII; encode UTF-8 for anything larger.
                if (value < 0x80) out += static_cast<char>(value);
                else if (value < 0x800) {
                    out += static_cast<char>(0xC0 | (value >> 6));
                    out += static_cast<char>(0x80 | (value & 0x3F));
                } else {
                    out += static_cast<char>(0xE0 | (value >> 12));
                    out += static_cast<char>(0x80 | ((value >> 6) & 0x3F));
                    out += static_cast<char>(0x80 | (value & 0x3F));
                }
            } else {
                out += text.substr(i, end - i + 1);
            }
        } else {
            out += text.substr(i, end - i + 1);
        }
        i = end + 1;
    }
    return out;
}

std::string trim(const std::string &value) {
    size_t begin = 0;
    while (begin < value.size() &&
           std::isspace(static_cast<unsigned char>(value[begin]))) begin++;
    size_t end = value.size();
    while (end > begin &&
           std::isspace(static_cast<unsigned char>(value[end - 1]))) end--;
    return value.substr(begin, end - begin);
}

}  // namespace

bool parse_xml_file(const std::string &path, const XmlHandlers &handlers,
                    std::string *error) {
    std::string data;
    if (!read_file(path, &data)) {
        if (error) *error = "cannot open XML: " + path;
        return false;
    }
    size_t pos = 0;
    while (pos < data.size()) {
        const size_t lt = data.find('<', pos);
        if (lt == std::string::npos) {
            if (handlers.text) handlers.text(decode_entities(data.substr(pos)));
            break;
        }
        if (lt > pos && handlers.text) {
            handlers.text(decode_entities(data.substr(pos, lt - pos)));
        }
        pos = lt;
        if (data.compare(pos, 4, "<!--") == 0) {
            const size_t end = data.find("-->", pos + 4);
            if (end == std::string::npos) {
                if (error) *error = "unclosed XML comment";
                return false;
            }
            pos = end + 3;
            continue;
        }
        if (data.compare(pos, 9, "<![CDATA[") == 0) {
            const size_t end = data.find("]]>", pos + 9);
            if (end == std::string::npos) {
                if (error) *error = "unclosed CDATA";
                return false;
            }
            if (handlers.text) handlers.text(data.substr(pos + 9, end - pos - 9));
            pos = end + 3;
            continue;
        }
        if (data.compare(pos, 2, "<?") == 0) {
            const size_t end = data.find("?>", pos + 2);
            if (end == std::string::npos) {
                if (error) *error = "unclosed processing instruction";
                return false;
            }
            pos = end + 2;
            continue;
        }
        if (data.compare(pos, 2, "<!") == 0) {
            const size_t end = data.find('>', pos + 2);
            if (end == std::string::npos) {
                if (error) *error = "unclosed declaration";
                return false;
            }
            pos = end + 1;
            continue;
        }
        if (data.compare(pos, 2, "</") == 0) {
            const size_t end = data.find('>', pos + 2);
            if (end == std::string::npos) {
                if (error) *error = "unclosed end tag";
                return false;
            }
            const std::string name =
                strip_prefix(trim(data.substr(pos + 2, end - pos - 2)));
            if (handlers.end) handlers.end(name);
            pos = end + 1;
            continue;
        }

        // Start tag. Find its closing '>' while respecting quoted values.
        size_t cursor = pos + 1;
        bool quote = false;
        char quote_char = 0;
        while (cursor < data.size()) {
            const char ch = data[cursor];
            if (quote) {
                if (ch == quote_char) quote = false;
            } else if (ch == '"' || ch == '\'') {
                quote = true;
                quote_char = ch;
            } else if (ch == '>') {
                break;
            }
            cursor++;
        }
        if (cursor >= data.size()) {
            if (error) *error = "unclosed start tag";
            return false;
        }
        std::string body = data.substr(pos + 1, cursor - pos - 1);
        bool self_closing = false;
        if (!body.empty() && body.back() == '/') {
            self_closing = true;
            body.pop_back();
        }
        size_t name_end = 0;
        while (name_end < body.size() &&
               !std::isspace(static_cast<unsigned char>(body[name_end]))) {
            name_end++;
        }
        const std::string name = strip_prefix(body.substr(0, name_end));
        std::map<std::string, std::string> attrs;
        size_t attr_pos = name_end;
        while (attr_pos < body.size()) {
            while (attr_pos < body.size() &&
                   std::isspace(static_cast<unsigned char>(body[attr_pos]))) {
                attr_pos++;
            }
            if (attr_pos >= body.size()) break;
            size_t attr_end = attr_pos;
            while (attr_end < body.size() && body[attr_end] != '=' &&
                   !std::isspace(static_cast<unsigned char>(body[attr_end]))) {
                attr_end++;
            }
            const std::string attr_name = strip_prefix(
                body.substr(attr_pos, attr_end - attr_pos));
            while (attr_end < body.size() &&
                   std::isspace(static_cast<unsigned char>(body[attr_end]))) {
                attr_end++;
            }
            if (attr_end >= body.size() || body[attr_end] != '=') {
                attr_pos = attr_end;
                continue;
            }
            attr_end++;
            while (attr_end < body.size() &&
                   std::isspace(static_cast<unsigned char>(body[attr_end]))) {
                attr_end++;
            }
            if (attr_end >= body.size() ||
                (body[attr_end] != '"' && body[attr_end] != '\'')) {
                attr_pos = attr_end;
                continue;
            }
            const char q = body[attr_end++];
            const size_t value_begin = attr_end;
            while (attr_end < body.size() && body[attr_end] != q) attr_end++;
            if (attr_end >= body.size()) {
                if (error) *error = "unclosed attribute";
                return false;
            }
            attrs[attr_name] = decode_entities(
                body.substr(value_begin, attr_end - value_begin));
            attr_pos = attr_end + 1;
        }
        if (handlers.start) handlers.start(name, attrs);
        if (self_closing && handlers.end) handlers.end(name);
        pos = cursor + 1;
    }
    return true;
}

}  // namespace busspy

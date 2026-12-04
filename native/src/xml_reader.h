#pragma once

#include <functional>
#include <map>
#include <string>

namespace busspy {

struct XmlHandlers {
    std::function<void(const std::string &name,
                       const std::map<std::string, std::string> &attrs)> start;
    std::function<void(const std::string &name)> end;
    std::function<void(const std::string &text)> text;
};

// Minimal streaming-style XML reader for the AUTOSAR metadata subset.
// The file is read in one buffer, but only start/end/text events are kept;
// no DOM is built. Namespace prefixes are stripped from element names.
bool parse_xml_file(const std::string &path, const XmlHandlers &handlers,
                    std::string *error);

}  // namespace busspy

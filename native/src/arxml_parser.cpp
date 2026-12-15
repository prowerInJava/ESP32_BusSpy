#include "arxml_parser.h"

#include <algorithm>
#include <cctype>
#include <cstdlib>
#include <map>
#include <set>
#include <unordered_map>
#include <vector>

#include "xml_reader.h"

namespace busspy {
namespace {

struct Trigger {
    std::string channel;
    std::string frame_name;
    uint32_t frame_id = 0;
    bool has_id = false;
    bool extended = false;
    bool is_fd = false;
    std::vector<std::string> out_ecus;
    std::vector<std::string> in_ecus;
    bool has_out = false;
};

std::string lower_alnum(const std::string &text) {
    std::string out;
    for (unsigned char ch : text) {
        if (std::isalnum(ch)) out += static_cast<char>(std::tolower(ch));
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

std::string last_path(const std::string &path) {
    const size_t slash = path.find_last_of('/');
    return slash == std::string::npos ? path : path.substr(slash + 1);
}

std::vector<std::string> split_path(const std::string &path) {
    std::vector<std::string> out;
    std::string part;
    for (char ch : path) {
        if (ch == '/') {
            if (!part.empty()) out.push_back(part);
            part.clear();
        } else {
            part += ch;
        }
    }
    if (!part.empty()) out.push_back(part);
    return out;
}

// AUTOSAR writes /EcuInstances/<ECU>/<port>/FramePort_In|Out; some extracts
// nest the instance under a cluster path, so the marker segment is searched.
std::string ecu_from_port_path(const std::string &path) {
    const std::vector<std::string> parts = split_path(path);
    for (size_t i = 0; i + 1 < parts.size(); i++) {
        std::string lowered;
        for (unsigned char ch : parts[i]) {
            lowered += static_cast<char>(std::tolower(ch));
        }
        if (lowered == "ecuinstances") return parts[i + 1];
    }
    return std::string();
}

std::string prefix_from_name(const std::string &name,
                             const std::vector<std::string> &channels) {
    const std::string lowered = lower_alnum(name);
    std::vector<std::string> stems;
    for (const auto &channel : channels) {
        std::string stem = lower_alnum(channel);
        if (stem.empty()) continue;
        stems.push_back(stem);
        const size_t chassis = stem.find("chassis");
        if (chassis != std::string::npos) {
            stems.push_back(stem.substr(0, chassis) + "chas" +
                            stem.substr(chassis + 7));
        }
        if (stem.rfind("zcu", 0) == 0) {
            stems.push_back("zcud" + stem.substr(3));
        }
        const size_t canfd = stem.find("canfd");
        if (canfd != std::string::npos) {
            stems.push_back("canfd" + stem.substr(canfd + 5));
        }
    }
    size_t best = std::string::npos;
    for (const auto &stem : stems) {
        if (stem.empty()) continue;
        const size_t at = lowered.find(stem);
        if (at > 0 && (best == std::string::npos || at < best)) best = at;
    }
    std::string prefix;
    if (best != std::string::npos) {
        prefix = name.substr(0, best);
    } else {
        size_t end = 0;
        while (end < name.size() &&
               (std::isalnum(static_cast<unsigned char>(name[end])) ||
                name[end] == '_')) end++;
        prefix = name.substr(0, end);
    }
    const size_t to_asdm = lower_alnum(prefix).find("toasdm");
    if (to_asdm != std::string::npos) prefix = prefix.substr(0, to_asdm);
    while (prefix.size() >= 2 &&
           std::isdigit(static_cast<unsigned char>(prefix.back())) &&
           (prefix[prefix.size() - 2] == 'r' || prefix[prefix.size() - 2] == 'R')) {
        const size_t fr = prefix.rfind("Fr");
        if (fr == std::string::npos) break;
        prefix.erase(fr);
    }
    return prefix.empty() ? "UNKNOWN" : prefix;
}

std::string canonical_node(const std::string &prefix, const std::string &ecu) {
    std::string lowered;
    for (unsigned char ch : prefix) {
        if (std::isalnum(ch)) lowered += static_cast<char>(std::tolower(ch));
    }
    if (lowered.rfind("adcu", 0) == 0 || lowered.rfind("asdm", 0) == 0) {
        return ecu;
    }
    static const std::map<std::string, std::string> aliases = {
        {"bcm", "BCM"}, {"rbcm", "RBCM"}, {"rbcmad", "RBCM"},
        {"pscm", "PSCM"}, {"pscm2b", "PSCM"}, {"sccm", "SCCM"},
        {"scm", "SCM"}, {"dhu", "DHU"}, {"ihu", "IHU"},
        {"ihuhud", "IHU_HUD"}, {"zcu", "ZCU"}, {"zcud", "ZCU"},
        {"zcup", "ZCU_P"}, {"pas", "PAS"}, {"flr", "FLR"},
        {"fsrl", "FSRL"}, {"fsrr", "FSRR"}, {"sodl", "SODL"},
        {"sodr", "SODR"}, {"ecm", "ECM"}, {"dim", "DIM"},
        {"rasm", "RASM"}, {"sas", "SAS"}, {"clcp", "CLCP"},
        {"xcmxcu", "XCM_XCU"},
    };
    auto it = aliases.find(lowered);
    if (it != aliases.end()) return it->second;
    std::string out;
    for (unsigned char ch : prefix) {
        if (std::isalnum(ch) || ch == '_') {
            out += static_cast<char>(std::toupper(ch));
        }
    }
    return out.empty() ? "UNKNOWN" : out;
}

}  // namespace

bool parse_arxml_metadata(const std::string &path, ArxmlNetwork *network,
                          std::string *error) {
    ArxmlNetwork result;
    std::string ecu;
    std::vector<std::string> ecu_names;
    std::string cluster;
    std::string channel;
    std::vector<std::string> stack;
    std::string text;
    std::unordered_map<std::string, uint32_t> lengths;
    std::vector<Trigger> triggers;

    bool in_frame = false;
    std::string frame_name;
    uint32_t frame_length = 0;
    Trigger trigger;
    bool in_trigger = false;

    XmlHandlers handlers;
    handlers.text = [&](const std::string &value) { text += value; };
    handlers.start = [&](const std::string &name,
                         const std::map<std::string, std::string> &) {
        stack.push_back(name);
        text.clear();
        if (name == "CAN-FRAME") {
            in_frame = true;
            frame_name.clear();
            frame_length = 0;
        } else if (name == "CAN-FRAME-TRIGGERING") {
            in_trigger = true;
            trigger = Trigger();
            trigger.channel = channel;
        }
    };
    handlers.end = [&](const std::string &name) {
        const std::string value = trim(text);
        if (!stack.empty() && stack.back() == name) stack.pop_back();
        const std::string parent = stack.empty() ? "" : stack.back();

        if (name == "SHORT-NAME") {
            if (parent == "ECU-INSTANCE") {
                if (std::find(ecu_names.begin(), ecu_names.end(), value) ==
                    ecu_names.end()) {
                    ecu_names.push_back(value);
                }
                if (ecu.empty()) ecu = value;
            } else if (parent == "CAN-CLUSTER") {
                cluster = value;
            } else if (parent == "CAN-PHYSICAL-CHANNEL") {
                channel = value;
                if (std::find(result.channels.begin(), result.channels.end(),
                              channel) == result.channels.end()) {
                    result.channels.push_back(channel);
                }
            } else if (parent == "CAN-FRAME") {
                frame_name = value;
            }
        } else if (name == "FRAME-LENGTH" && parent == "CAN-FRAME") {
            char *end = nullptr;
            const unsigned long parsed = std::strtoul(value.c_str(), &end, 0);
            if (end && *end == '\0') frame_length = static_cast<uint32_t>(parsed);
        } else if (name == "FRAME-REF" && in_trigger) {
            trigger.frame_name = last_path(value);
        } else if (name == "IDENTIFIER" && in_trigger) {
            char *end = nullptr;
            const unsigned long parsed = std::strtoul(value.c_str(), &end, 0);
            if (end && *end == 0) {
                trigger.frame_id = static_cast<uint32_t>(parsed);
                trigger.has_id = true;
            }
        } else if (name == "CAN-ADDRESSING-MODE" && in_trigger) {
            trigger.extended = value.find("EXTENDED") != std::string::npos;
        } else if (name == "CAN-FD-FRAME-SUPPORT" && in_trigger) {
            std::string lowered = value;
            for (char &ch : lowered) {
                ch = static_cast<char>(std::tolower(static_cast<unsigned char>(ch)));
            }
            if (lowered == "true" || lowered == "1") trigger.is_fd = true;
        } else if (name == "CAN-FRAME-TX-BEHAVIOR" && in_trigger) {
            if (value.find("CAN-FD") != std::string::npos) trigger.is_fd = true;
        } else if (name == "FRAME-PORT-REF" && in_trigger) {
            const bool is_out = value.find("FramePort_Out") != std::string::npos;
            if (is_out) trigger.has_out = true;
            const std::string port_ecu = ecu_from_port_path(value);
            if (!port_ecu.empty()) {
                std::vector<std::string> &target =
                    is_out ? trigger.out_ecus : trigger.in_ecus;
                if (std::find(target.begin(), target.end(), port_ecu) ==
                    target.end()) {
                    target.push_back(port_ecu);
                }
            }
        } else if (name == "CAN-FRAME-TRIGGERING") {
            if (in_trigger && trigger.has_id) {
                if (trigger.channel.empty()) trigger.channel = cluster;
                triggers.push_back(trigger);
            }
            in_trigger = false;
        } else if (name == "CAN-FRAME") {
            if (!frame_name.empty()) lengths[frame_name] = frame_length;
            in_frame = false;
            (void)in_frame;
        } else if (name == "CAN-PHYSICAL-CHANNEL") {
            channel.clear();
        } else if (name == "CAN-CLUSTER") {
            cluster.clear();
        }
        text.clear();
    };

    if (!parse_xml_file(path, handlers, error)) return false;
    if (ecu.empty()) ecu = "ECU";
    result.ecu = ecu;

    std::set<std::string> nodes;
    nodes.insert(ecu);
    for (const auto &name : ecu_names) nodes.insert(name);
    for (const auto &item : triggers) {
        const std::string prefix = prefix_from_name(item.frame_name,
                                                    result.channels);
        ArxmlFrame frame;
        frame.name = item.frame_name;
        frame.channel = item.channel;
        frame.frame_id = item.frame_id;
        frame.extended = item.extended;
        frame.length = lengths.count(item.frame_name)
                           ? lengths[item.frame_name] : 0;
        frame.is_fd = item.is_fd || frame.length > 8;
        std::string sender;
        std::string direction;
        if (!item.out_ecus.empty()) {
            sender = item.out_ecus.front();
            direction = sender == ecu ? "tx" : "rx";
        } else if (item.has_out) {
            sender = ecu;
            direction = "tx";
        } else {
            sender = canonical_node(prefix, ecu);
            direction = "rx";
        }
        frame.sender = sender;
        frame.direction = direction;
        if (!item.in_ecus.empty()) {
            frame.receivers = item.in_ecus;
        } else if (direction == "rx") {
            frame.receivers.push_back(ecu);
        }
        for (const auto &name : item.out_ecus) nodes.insert(name);
        for (const auto &name : item.in_ecus) nodes.insert(name);
        if (item.out_ecus.empty()) nodes.insert(sender);
        if (direction == "tx" && item.in_ecus.empty()) {
            const std::string peer = canonical_node(prefix, ecu);
            if (peer != ecu) nodes.insert(peer);
        }
        result.frames.push_back(std::move(frame));
    }
    result.nodes.push_back(ecu);
    for (const auto &node : nodes) {
        if (node != ecu) result.nodes.push_back(node);
    }
    *network = std::move(result);
    return true;
}

}  // namespace busspy

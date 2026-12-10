#pragma once

#include <string>

#include "model.h"

namespace busspy {

bool parse_arxml_metadata(const std::string &path, ArxmlNetwork *network,
                          std::string *error);

}  // namespace busspy

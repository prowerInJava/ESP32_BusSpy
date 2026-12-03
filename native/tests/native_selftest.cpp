#include <cmath>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

#include "busspy_db.h"

static int failures = 0;

static void check(bool condition, const char *name,
                  const std::string &detail = "") {
    std::printf("[%s] %s%s%s\n", condition ? "ok" : "FAIL", name,
                detail.empty() ? "" : "  ", detail.c_str());
    if (!condition) failures++;
}

int main(int argc, char **argv) {
    const char *path = argc > 1 ? argv[1] : "fixtures/test.dbc";
    BsError error{};
    bs_db *db = nullptr;
    if (bs_db_load_file(path, "utf-8", 0, nullptr, nullptr, &db, &error) != 0) {
        std::printf("load failed: %s\n", error.message);
        return 1;
    }
    check(bs_abi_version() == 1, "abi version");
    size_t need = 0;
    check(bs_db_dump_json(db, nullptr, 0, &need, &error) == BS_E_BUFFER_SMALL &&
              need > 10, "metadata size");
    std::vector<char> metadata(need + 1);
    check(bs_db_dump_json(db, metadata.data(), metadata.size(), &need, &error) ==
              BS_OK, "metadata dump");
    check(std::string(metadata.data()).find("\"TestClassic\"") !=
              std::string::npos, "metadata message name");

    const int32_t classic = bs_message_index(db, "TestClassic");
    check(classic == 0, "classic index", std::to_string(classic));
    check(bs_message_index(db, "TestFloat") == 1, "float index");
    check(bs_message_index(db, "TestExt") == 2, "extended index");

    // signal order: Counter, Temp, Big, Mux, MuxA, MuxB
    BsValue values[6]{};
    values[0].size = sizeof(BsValue);
    values[0].kind = 1;
    values[0].i64 = 5;
    values[1].size = sizeof(BsValue);
    values[1].kind = 2;
    values[1].f64 = -30.0;
    values[2].size = sizeof(BsValue);
    values[2].kind = 1;
    values[2].i64 = 0x1234;
    values[3].size = sizeof(BsValue);
    values[3].kind = 1;
    values[3].i64 = 0;
    values[4].size = sizeof(BsValue);
    values[4].kind = 1;
    values[4].i64 = 0xABC;
    values[5].size = sizeof(BsValue);
    values[5].kind = 0;

    uint8_t frame[64]{};
    uint32_t out_len = 0;
    const int encode_rc = bs_encode(db, classic, values, 6, frame,
                                    sizeof(frame), &out_len, &error);
    check(encode_rc == BS_OK, "encode classic", error.message);
    check(out_len == 8, "classic length", std::to_string(out_len));
    check(frame[0] == 5, "counter byte", std::to_string(frame[0]));
    check(frame[1] == 20, "temp raw", std::to_string(frame[1]));
    if (!(frame[2] == 0x12 && frame[3] == 0x34)) {
        std::printf("  frame bytes:");
        for (int i = 0; i < 8; i++) {
            std::printf(" %02X", frame[i]);
        }
        std::printf("\n");
    }
    check(frame[2] == 0x12 && frame[3] == 0x34, "motorola bytes");

    BsValue decoded[8]{};
    uint32_t count = 0;
    check(bs_decode(db, classic, frame, out_len, decoded, 8, &count, &error) ==
              BS_OK, "decode classic", error.message);
    check(count == 6, "signal count", std::to_string(count));
    check(decoded[0].kind == 1 && decoded[0].i64 == 5, "counter decode");
    check(decoded[1].kind == 2 &&
              std::fabs(decoded[1].f64 - (-30.0)) < 1e-9, "temp decode");
    check(decoded[2].kind == 1 && decoded[2].i64 == 0x1234,
          "motorola decode");
    check(decoded[3].kind == 1 && decoded[3].i64 == 0, "mux selector");
    check(decoded[4].kind == 1 && decoded[4].i64 == 0xABC, "mux A");
    check(decoded[5].kind == 0, "inactive mux B absent");

    const int32_t float_index = bs_message_index(db, "TestFloat");
    BsValue float_values[2]{};
    float_values[0].size = sizeof(BsValue);
    float_values[0].kind = 2;
    float_values[0].f64 = 1.5;
    float_values[1].size = sizeof(BsValue);
    float_values[1].kind = 2;
    float_values[1].f64 = -2.25;
    uint8_t float_frame[12]{};
    check(bs_encode(db, float_index, float_values, 2, float_frame,
                    sizeof(float_frame), &out_len, &error) == BS_OK,
          "encode float");
    BsValue float_decoded[2]{};
    check(bs_decode(db, float_index, float_frame, out_len, float_decoded, 2,
                    &count, &error) == BS_OK, "decode float");
    check(std::fabs(float_decoded[0].f64 - 1.5) < 1e-6 &&
              std::fabs(float_decoded[1].f64 + 2.25) < 1e-6,
          "float values");

    const int32_t ext = bs_message_index(db, "TestExt");
    BsValue ext_values[2]{};
    ext_values[0].size = sizeof(BsValue);
    ext_values[0].kind = 1;
    ext_values[0].i64 = 0xDEADBEEF;
    ext_values[1].size = sizeof(BsValue);
    ext_values[1].kind = 1;
    ext_values[1].i64 = -7;
    uint8_t ext_frame[64]{};
    check(bs_encode(db, ext, ext_values, 2, ext_frame, sizeof(ext_frame),
                    &out_len, &error) == BS_OK, "encode extended");
    check(out_len == 64, "extended length");
    BsValue ext_decoded[2]{};
    check(bs_decode(db, ext, ext_frame, out_len, ext_decoded, 2, &count,
                    &error) == BS_OK, "decode extended");
    check(ext_decoded[0].i64 == 0xDEADBEEF, "wide value");
    check(ext_decoded[1].i64 == -7, "signed value");

    bs_db_free(db);

    const char *arxml = argc > 2 ? argv[2] : "fixtures/mini.arxml";
    size_t arxml_need = 0;
    check(bs_arxml_scan(arxml, nullptr, 0, &arxml_need, &error) ==
              BS_E_BUFFER_SMALL && arxml_need > 10,
          "ARXML metadata size");
    std::vector<char> arxml_json(arxml_need + 1);
    check(bs_arxml_scan(arxml, arxml_json.data(), arxml_json.size(),
                        &arxml_need, &error) == BS_OK,
          "ARXML metadata dump");
    const std::string arxml_text(arxml_json.data());
    check(arxml_text.find("\"ecu\":\"ADCU11\"") != std::string::npos,
          "ARXML ECU");
    check(arxml_text.find("\"name\":\"AdcuZCUCANFD1Fr34\"") !=
              std::string::npos, "ARXML TX frame");
    check(arxml_text.find("\"name\":\"BcmZCUCANFD1Fr29\"") !=
              std::string::npos, "ARXML RX frame");

    if (failures) {
        std::printf("FAILED: %d\n", failures);
        return 1;
    }
    std::printf("all native checks passed\n");
    return 0;
}

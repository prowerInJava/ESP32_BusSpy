#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef _WIN32
#  ifdef BUSSPY_DB_BUILD
#    define BS_API __declspec(dllexport)
#  else
#    define BS_API __declspec(dllimport)
#  endif
#else
#  define BS_API __attribute__((visibility("default")))
#endif

#ifdef __cplusplus
extern "C" {
#endif

#define BS_ABI_VERSION 1u

#define BS_OK 0
#define BS_E_ARG -1
#define BS_E_LOAD -2
#define BS_E_BUFFER_SMALL -3
#define BS_E_PARSE -4
#define BS_E_RANGE -5
#define BS_E_UNKNOWN -6
#define BS_E_UNSUPPORTED -7

typedef struct bs_db bs_db;

typedef struct {
    int32_t code;
    char message[512];
} BsError;

/* kind: 0 = absent (truncated/inactive mux), 1 = integer, 2 = float */
typedef struct {
    uint32_t size;
    uint32_t kind;
    int64_t i64;
    double f64;
} BsValue;

typedef struct {
    const uint8_t *data;
    uint32_t len;
    uint32_t reserved;
} BsFrameView;

/* stage: 0 loading, 1 parsing, 2 indexing, 3 done */
typedef void (*bs_progress_fn)(uint32_t stage, uint64_t done, uint64_t total,
                               void *user);

BS_API uint32_t bs_abi_version(void);
BS_API const char *bs_build_info(void);

/* Load a DBC/ARXML file. Returns 0 on success, negative on failure.
 * `encoding` may be NULL/"utf-8". `out` is set only on success. */
BS_API int bs_db_load_file(const char *utf8_path, const char *encoding,
                           uint32_t flags, bs_progress_fn progress,
                           void *user, bs_db **out, BsError *error);

BS_API void bs_db_free(bs_db *db);

/* Two-call JSON metadata export: pass buf=NULL/cap=0 to get required size.
 * Returns 0 on success or BS_E_BUFFER_SMALL with *need set. */
BS_API int bs_db_dump_json(const bs_db *db, char *buf, size_t cap,
                           size_t *need, BsError *error);

/* Message lookup by exact name. Returns -1 when absent. */
BS_API int32_t bs_message_index(const bs_db *db, const char *name);

/* Phase 2a: scan ARXML channel/frame/ECU routing metadata into JSON.
 * Does not parse signals. Two-call buffer convention like dump_json. */
BS_API int bs_arxml_scan(const char *utf8_path, char *buf, size_t cap,
                         size_t *need, BsError *error);

/* Decode one frame. `out` must have room for the message's signal count.
 * `out_count` receives the signal count. Absent signals have kind=0. */
BS_API int bs_decode(const bs_db *db, uint32_t msg_index,
                     const uint8_t *data, uint32_t len,
                     BsValue *out, uint32_t cap, uint32_t *out_count,
                     BsError *error);

/* Encode one frame. `values` is indexed like metadata signal order.
 * Missing/absent signals follow cantools strict=False semantics.
 * Returns 0 or BS_E_*; *out_len is the produced byte length. */
BS_API int bs_encode(const bs_db *db, uint32_t msg_index,
                     const BsValue *values, uint32_t count,
                     uint8_t *out, uint32_t cap, uint32_t *out_len,
                     BsError *error);

#ifdef __cplusplus
}
#endif

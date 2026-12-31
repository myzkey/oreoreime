/* The conversion engine for other languages.
 *
 * All text is UTF-8 with a length and no zero at its end. Settings are a JSON
 * array of the command line's arguments, such as ["--dictionary", "/path"];
 * requests and answers are the JSON objects of the command line with --trace,
 * without "OREOREIME:" in front. A request with "final": true is answered with
 * candidates to show; without it they come with what a ranking model needs. Settings and requests may have 65536 bytes,
 * and an answer 67108864; a reading may have 256 characters.
 *
 * Words that were looked up are kept in memory for the next requests, but none
 * of a request with "protected": true or "private": true. oreoreime_core_forget
 * drops those that are there.
 *
 * An engine answers one request at a time: calls from several threads wait for
 * each other. Only oreoreime_core_give_up returns at once while another call is
 * running. An engine and its text may be used and freed on any thread.
 */
#ifndef OREOREIME_CORE_H
#define OREOREIME_CORE_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

typedef struct OreoreIMECore OreoreIMECore;

/* Owned by the caller, who gives it back with oreoreime_core_free. */
typedef struct {
  uint8_t *bytes;
  size_t length;
} OreoreIMEText;

enum {
  OREOREIME_OK = 0,
  /* The caller's mistake: missing, too long or malformed input. */
  OREOREIME_INVALID = 1,
  /* The files or the request could not be used. The engine still works. */
  OREOREIME_FAILED = 2,
  /* An error inside the engine. It answers nothing more; close it. */
  OREOREIME_BROKEN = 3
};

/* Changes when callers have to. This header describes version 1. */
uint32_t oreoreime_core_version(void);

/* Opens the files that the settings name. `error` gets a description unless it
 * is NULL, also on success, where it is empty. */
int32_t oreoreime_core_open(const uint8_t *settings, size_t length,
                            OreoreIMECore **engine, OreoreIMEText *error);

/* `answer` gets the answer, or a description of the error. A request that was
 * given up is answered with "cancelled": true. */
int32_t oreoreime_core_answer(const OreoreIMECore *engine,
                              const uint8_t *request, size_t length,
                              OreoreIMEText *answer);

/* Gives up the requests whose "id" is not above this one. */
void oreoreime_core_give_up(const OreoreIMECore *engine, uint64_t request);

/* Nothing is kept of the requests until now. Waits for one that is running. */
void oreoreime_core_forget(const OreoreIMECore *engine);

/* Frees the text and clears it, so that freeing it again does nothing. */
void oreoreime_core_free(OreoreIMEText *text);

/* No other call may be running or follow. */
void oreoreime_core_close(OreoreIMECore *engine);

#ifdef __cplusplus
}
#endif
#endif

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
 * An engine is a number that the library gives out, never the same one twice;
 * 0 is none. Every call looks it up, so one that was closed or never opened is
 * refused with OREOREIME_INVALID, whatever thread asks and whenever. Engines
 * share nothing: each has its own words, and giving up, forgetting or closing
 * one leaves the others alone.
 *
 * An engine answers one request at a time: calls from several threads wait for
 * each other. oreoreime_core_give_up and oreoreime_core_close return at once
 * while another call is running. An engine and its text may be used and freed
 * on any thread.
 *
 * No panic of the library reaches the caller: it becomes OREOREIME_BROKEN.
 * What the library cannot check is the caller's: that a pointer with a length
 * has that many bytes, and that a text given to oreoreime_core_free is one the
 * library wrote, unchanged, and freed by one thread only. Any pointer may be
 * NULL; a call is then refused or does nothing.
 */
#ifndef OREOREIME_CORE_H
#define OREOREIME_CORE_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

typedef uint64_t OreoreIMECore;

/* Owned by the caller, who gives it back with oreoreime_core_free. A text that
 * is written to is overwritten, so it must be empty or freed before. */
typedef struct {
  uint8_t *bytes;
  size_t length;
} OreoreIMEText;

enum {
  OREOREIME_OK = 0,
  /* The caller's mistake: missing, too long or malformed input, or an engine
   * that is not open. */
  OREOREIME_INVALID = 1,
  /* The files or the request could not be used. The engine still works. */
  OREOREIME_FAILED = 2,
  /* An error inside the engine. It answers nothing more; close it. */
  OREOREIME_BROKEN = 3
};

/* Changes when callers have to. This header describes version 2. Version 1
 * gave out the address of an engine instead of a number. */
uint32_t oreoreime_core_version(void);

/* Opens the files that the settings name. `engine` gets the engine, or 0.
 * `error` gets a description unless it is NULL, also on success, where it is
 * empty. */
int32_t oreoreime_core_open(const uint8_t *settings, size_t length,
                            OreoreIMECore *engine, OreoreIMEText *error);

/* `answer` gets the answer, or a description of the error. A request that was
 * given up is answered with "cancelled": true. */
int32_t oreoreime_core_answer(OreoreIMECore engine, const uint8_t *request,
                              size_t length, OreoreIMEText *answer);

/* Gives up the requests whose "id" is not above this one. */
int32_t oreoreime_core_give_up(OreoreIMECore engine, uint64_t request);

/* Nothing is kept of the requests until now. Waits for one that is running. */
int32_t oreoreime_core_forget(OreoreIMECore engine);

/* Frees the text and clears it, so that freeing it again does nothing. */
void oreoreime_core_free(OreoreIMEText *text);

/* Closes the engine: later calls with it are refused. A request that is
 * running is given up, as far as it has an "id", and the engine is freed when
 * it returns. Closing again is refused and does nothing. */
int32_t oreoreime_core_close(OreoreIMECore engine);

#ifdef __cplusplus
}
#endif
#endif

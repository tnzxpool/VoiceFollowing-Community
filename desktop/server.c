/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 */
#include "vf_core.h"
#include "vf_live.h"

#include <ctype.h>
#include <errno.h>
#include <math.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#ifdef VF_DEMO_BUILD
#include <shellapi.h>
#endif
typedef SOCKET vf_socket;
#define VF_INVALID_SOCKET INVALID_SOCKET
#define vf_close closesocket
#else
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <unistd.h>
typedef int vf_socket;
#define VF_INVALID_SOCKET (-1)
#define vf_close close
#endif

#define REQUEST_CAPACITY 131072
#define RESPONSE_CAPACITY 65536
#define PATH_CAPACITY 1024
#define LAST_WORD_DELAY_MAX_MS 700u
#define LAST_WORD_DELAY_DEFAULT_MS 200u

static volatile sig_atomic_t running = 1;
static vf_engine engine;
static vf_live *live_session = NULL;
static char live_init_error[256];
static uint32_t last_word_delay_ms = LAST_WORD_DELAY_DEFAULT_MS;
static int pending_line_rollover = 0;
static uint64_t pending_line_started_ms = 0u;
static char pending_line_transcript[256];
#ifdef _WIN32
static CRITICAL_SECTION engine_lock;
static void lock_engine(void) { EnterCriticalSection(&engine_lock); }
static void unlock_engine(void) { LeaveCriticalSection(&engine_lock); }
#else
static void lock_engine(void) { }
static void unlock_engine(void) { }
#endif
#ifdef VF_EMBEDDED_WEB
static const char *web_root = NULL;
int vf_embedded_web_find(const char *path, const unsigned char **data, size_t *length);
#else
static const char *web_root = "web";
#endif

static const char *demo_text =
    "[Am]Questa è la riga precedente e [F]prepara il cantante\n"
    "[C]Ora la voce guida il testo senza usare la [G]rete\n"
    "La riga successiva resta visibile prima del cambio\n"
    "Se il segnale scompare il sistema si ferma\n"
    "Un comando manuale permette di riprendere subito\n"
    "Telefono e tablet condividono lo stesso motore";

static uint64_t monotonic_ms(void) {
#ifdef _WIN32
    return (uint64_t)GetTickCount64();
#else
    struct timespec value;
    if (timespec_get(&value, TIME_UTC) != TIME_UTC) return 0u;
    return (uint64_t)value.tv_sec * 1000u + (uint64_t)value.tv_nsec / 1000000u;
#endif
}

static void clear_pending_line_locked(void) {
    pending_line_rollover = 0;
    pending_line_started_ms = 0u;
    pending_line_transcript[0] = '\0';
}

static void apply_pending_line_locked(uint64_t now_ms) {
    if (!pending_line_rollover) return;
    uint32_t delay_ms = last_word_delay_ms > LAST_WORD_DELAY_MAX_MS
        ? LAST_WORD_DELAY_MAX_MS : last_word_delay_ms;
    if (now_ms < pending_line_started_ms || now_ms - pending_line_started_ms < delay_ms) return;
    (void)vf_engine_follow_transcript_policy(&engine, pending_line_transcript,
                                             strlen(pending_line_transcript), 0, 1, NULL);
    clear_pending_line_locked();
}

static void on_live_transcript(void *user, const char *text, size_t length, int is_final) {
    (void)user;
    lock_engine();
    int pending = 0;
    int allow_early = last_word_delay_ms == 0u;
    (void)vf_engine_follow_transcript_policy(&engine, text, length, is_final,
                                             allow_early, &pending);
    if (pending && last_word_delay_ms > 0u) {
        if (!pending_line_rollover) pending_line_started_ms = monotonic_ms();
        pending_line_rollover = 1;
        size_t copy_length = length < sizeof(pending_line_transcript) - 1u
            ? length : sizeof(pending_line_transcript) - 1u;
        memcpy(pending_line_transcript, text, copy_length);
        pending_line_transcript[copy_length] = '\0';
        apply_pending_line_locked(monotonic_ms());
    } else {
        clear_pending_line_locked();
    }
    unlock_engine();
}

static void on_signal(int ignored) {
    (void)ignored;
    running = 0;
}

static int socket_init(void) {
#ifdef _WIN32
    WSADATA data;
    return WSAStartup(MAKEWORD(2, 2), &data) == 0 ? 0 : -1;
#else
    return 0;
#endif
}

static void socket_cleanup(void) {
#ifdef _WIN32
    WSACleanup();
#endif
}

static int send_all(vf_socket client, const char *data, size_t length) {
    size_t sent = 0;
    while (sent < length) {
#ifdef _WIN32
        int n = send(client, data + sent, (int)(length - sent), 0);
#else
        ssize_t n = send(client, data + sent, length - sent, 0);
#endif
        if (n <= 0) return -1;
        sent += (size_t)n;
    }
    return 0;
}

static void respond(vf_socket client, int status, const char *type, const char *body, size_t length) {
    char header[512];
    const char *label = status == 200 ? "OK" : status == 201 ? "Created" : status == 400 ? "Bad Request" :
                        status == 404 ? "Not Found" : "Internal Server Error";
    int n = snprintf(header, sizeof(header),
        "HTTP/1.1 %d %s\r\nContent-Type: %s\r\nContent-Length: %zu\r\n"
        "Cache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        status, label, type, length);
    if (n > 0) {
        (void)send_all(client, header, (size_t)n);
        (void)send_all(client, body, length);
    }
}

static const char *mime_type(const char *path) {
    const char *ext = strrchr(path, '.');
    if (ext == NULL) return "application/octet-stream";
    if (strcmp(ext, ".html") == 0) return "text/html; charset=utf-8";
    if (strcmp(ext, ".css") == 0) return "text/css; charset=utf-8";
    if (strcmp(ext, ".js") == 0) return "text/javascript; charset=utf-8";
    if (strcmp(ext, ".svg") == 0) return "image/svg+xml";
    return "application/octet-stream";
}

static void serve_file(vf_socket client, const char *request_path) {
    const char *relative = strcmp(request_path, "/") == 0 ? "index.html" : request_path + 1;
    if (strstr(relative, "..") != NULL || strchr(relative, '\\') != NULL) {
        respond(client, 400, "text/plain", "invalid path", 12);
        return;
    }
#ifdef VF_EMBEDDED_WEB
    if (web_root == NULL) {
        const unsigned char *data = NULL;
        size_t length = 0;
        if (!vf_embedded_web_find(relative, &data, &length)) {
            respond(client, 404, "text/plain", "not found", 9);
            return;
        }
        respond(client, 200, mime_type(relative), (const char *)data, length);
        return;
    }
#endif
    char full_path[PATH_CAPACITY];
    int pn = snprintf(full_path, sizeof(full_path), "%s/%s", web_root, relative);
    if (pn < 0 || (size_t)pn >= sizeof(full_path)) {
        respond(client, 400, "text/plain", "path too long", 13);
        return;
    }
    FILE *file = fopen(full_path, "rb");
    if (file == NULL) {
        respond(client, 404, "text/plain", "not found", 9);
        return;
    }
    if (fseek(file, 0, SEEK_END) != 0) { fclose(file); respond(client, 500, "text/plain", "read error", 10); return; }
    long size = ftell(file);
    if (size < 0 || size > 4 * 1024 * 1024) { fclose(file); respond(client, 500, "text/plain", "file too large", 14); return; }
    rewind(file);
    char *data = (char *)malloc((size_t)size + 1);
    if (data == NULL) { fclose(file); respond(client, 500, "text/plain", "out of memory", 13); return; }
    size_t read_count = fread(data, 1, (size_t)size, file);
    fclose(file);
    respond(client, 200, mime_type(full_path), data, read_count);
    free(data);
}

static void respond_state(vf_socket client, int status) {
    char json[RESPONSE_CAPACITY];
    lock_engine();
    apply_pending_line_locked(monotonic_ms());
    size_t length = vf_engine_snapshot_json(&engine, json, sizeof(json));
    unlock_engine();
    if (length == 0) respond(client, 500, "application/json", "{\"error\":\"snapshot\"}", 20);
    else respond(client, status, "application/json; charset=utf-8", json, length);
}

static size_t json_escape_local(const char *value, char *out, size_t capacity) {
    if (value == NULL || out == NULL || capacity == 0u) return 0u;
    size_t used = 0u;
    for (const unsigned char *cursor = (const unsigned char *)value; *cursor != 0u; ++cursor) {
        const char *escape = NULL;
        if (*cursor == '"') escape = "\\\"";
        else if (*cursor == '\\') escape = "\\\\";
        else if (*cursor == '\n' || *cursor == '\r' || *cursor == '\t') escape = " ";
        if (escape != NULL) {
            size_t length = strlen(escape);
            if (used + length >= capacity) break;
            memcpy(out + used, escape, length);
            used += length;
        } else if (*cursor >= 0x20u) {
            if (used + 1u >= capacity) break;
            out[used++] = (char)*cursor;
        }
    }
    out[used] = '\0';
    return used;
}

static size_t health_json(char *json, size_t capacity) {
    if (json == NULL || capacity == 0u) return 0u;
    vf_live_snapshot live;
    vf_live_get_snapshot(live_session, &live);
    char description[384];
    char partial[512];
    char error[512];
    (void)json_escape_local(live.description, description, sizeof(description));
    (void)json_escape_local(live.partial, partial, sizeof(partial));
    const char *source_error = live.error[0] != '\0' ? live.error : live_init_error;
    (void)json_escape_local(source_error, error, sizeof(error));
    double model_average_ms = live.audio_chunks > 0u
        ? (double)live.model_processing_us / (double)live.audio_chunks / 1000.0 : 0.0;
    double model_peak_ms = (double)live.model_peak_us / 1000.0;
    lock_engine();
    uint32_t timing_delay_ms = last_word_delay_ms;
    unlock_engine();
    int written = snprintf(json, capacity,
        "{\"ok\":true,\"core\":\"c17\",\"mode\":\"%s\","
        "\"audioCapture\":%s,\"audioDeviceAvailable\":%s,\"acousticModel\":%s,"
        "\"modelDescription\":\"%s\",\"inputLevelDb\":%.1f,"
        "\"pcmSamples\":%llu,\"audioChunks\":%llu,\"modelResults\":%llu,"
        "\"audioBufferMs\":%u,\"modelAverageMs\":%.3f,\"modelPeakMs\":%.3f,"
        "\"grammarActive\":%s,\"grammarPhrases\":%u,"
        "\"lastWordDelayMs\":%u,\"lastWordDelayMaxMs\":%u,"
        "\"partial\":\"%s\",\"error\":\"%s\",\"ui\":\"%s\"}",
        live.model_loaded ? "live-model-baseline" : "model-unavailable",
        live.capture_active ? "true" : "false",
        live.audio_device_available ? "true" : "false",
        live.model_loaded ? "true" : "false",
        description, live.input_level_db,
        (unsigned long long)live.pcm_samples,
        (unsigned long long)live.audio_chunks,
        (unsigned long long)live.model_results,
        live.audio_buffer_ms, model_average_ms, model_peak_ms,
        live.grammar_active ? "true" : "false", live.grammar_phrases,
        timing_delay_ms, LAST_WORD_DELAY_MAX_MS,
        partial, error,
#ifdef VF_EMBEDDED_WEB
        "embedded"
#else
        "filesystem"
#endif
    );
    return written > 0 && (size_t)written < capacity ? (size_t)written : 0u;
}

static void respond_health(vf_socket client) {
    char json[3072];
    size_t length = health_json(json, sizeof(json));
    if (length == 0u) {
        respond(client, 500, "application/json", "{\"error\":\"health\"}", 18);
        return;
    }
    respond(client, 200, "application/json; charset=utf-8", json, length);
}

static void respond_live(vf_socket client) {
    char health[3072];
    char snapshot[RESPONSE_CAPACITY];
    size_t health_length = health_json(health, sizeof(health));
    lock_engine();
    apply_pending_line_locked(monotonic_ms());
    size_t snapshot_length = vf_engine_snapshot_json(&engine, snapshot, sizeof(snapshot));
    unlock_engine();
    if (health_length == 0u || snapshot_length == 0u) {
        respond(client, 500, "application/json", "{\"error\":\"live snapshot\"}", 25);
        return;
    }
    size_t combined_capacity = health_length + snapshot_length + 24u;
    char *combined = (char *)malloc(combined_capacity);
    if (combined == NULL) {
        respond(client, 500, "application/json", "{\"error\":\"memory\"}", 18);
        return;
    }
    int written = snprintf(combined, combined_capacity,
                           "{\"health\":%s,\"state\":%s}", health, snapshot);
    if (written <= 0 || (size_t)written >= combined_capacity) {
        respond(client, 500, "application/json", "{\"error\":\"live\"}", 16);
    }
    else respond(client, 200, "application/json; charset=utf-8", combined, (size_t)written);
    free(combined);
}

static int body_is(const char *body, size_t length, const char *expected) {
    size_t n = strlen(expected);
    while (length > 0 && (body[length - 1] == '\r' || body[length - 1] == '\n' || body[length - 1] == ' ')) --length;
    return length == n && memcmp(body, expected, n) == 0;
}

#ifndef VF_DEMO_BUILD
static int parse_confidence(const char *body, size_t length, float *out) {
    if (body == NULL || out == NULL || length == 0 || length >= 64) return 0;
    char value[64];
    memcpy(value, body, length);
    value[length] = '\0';
    errno = 0;
    char *end = NULL;
    float parsed = strtof(value, &end);
    if (end == value || errno == ERANGE || !isfinite(parsed)) return 0;
    while (*end != '\0' && isspace((unsigned char)*end)) ++end;
    if (*end != '\0' || parsed < 0.0f || parsed > 1.0f) return 0;
    *out = parsed;
    return 1;
}

#endif

static int parse_timing_ms(const char *body, size_t length, uint32_t *out) {
    if (body == NULL || out == NULL || length == 0u || length >= 16u) return 0;
    char value[16];
    memcpy(value, body, length);
    value[length] = '\0';
    errno = 0;
    char *end = NULL;
    unsigned long parsed = strtoul(value, &end, 10);
    if (end == value || errno == ERANGE) return 0;
    while (*end != '\0' && isspace((unsigned char)*end)) ++end;
    if (*end != '\0' || parsed > LAST_WORD_DELAY_MAX_MS) return 0;
    *out = (uint32_t)parsed;
    return 1;
}

static void respond_settings(vf_socket client) {
    char json[160];
    lock_engine();
    uint32_t delay_ms = last_word_delay_ms;
    unlock_engine();
    int length = snprintf(json, sizeof(json),
                          "{\"lastWordDelayMs\":%u,\"lastWordDelayMaxMs\":%u}",
                          delay_ms, LAST_WORD_DELAY_MAX_MS);
    if (length <= 0 || (size_t)length >= sizeof(json)) {
        const char *message = "{\"error\":\"settings\"}";
        respond(client, 500, "application/json", message, strlen(message));
    } else {
        respond(client, 200, "application/json; charset=utf-8", json, (size_t)length);
    }
}

static void handle_api(vf_socket client, const char *method, const char *path, const char *body, size_t body_length) {
    if (strcmp(method, "GET") == 0 && strcmp(path, "/api/health") == 0) {
        respond_health(client);
    } else if (strcmp(method, "GET") == 0 && strcmp(path, "/api/settings") == 0) {
        respond_settings(client);
    } else if (strcmp(method, "GET") == 0 && strcmp(path, "/api/live") == 0) {
        respond_live(client);
    } else if (strcmp(method, "GET") == 0 && strcmp(path, "/api/state") == 0) {
        respond_state(client, 200);
    } else if (strcmp(method, "POST") == 0 && strcmp(path, "/api/song") == 0) {
        vf_live_reset(live_session);
        lock_engine();
        clear_pending_line_locked();
        int result = vf_engine_load_text(&engine, body, body_length);
        unlock_engine();
        if (result != 0) respond(client, 400, "application/json", "{\"error\":\"invalid song\"}", 24);
        else {
            (void)vf_live_set_grammar(live_session, body, body_length);
            respond_state(client, 201);
        }
    } else if (strcmp(method, "POST") == 0 && strcmp(path, "/api/settings") == 0) {
        uint32_t value = 0u;
        if (!parse_timing_ms(body, body_length, &value)) {
            const char *message = "{\"error\":\"invalid timing\"}";
            respond(client, 400, "application/json", message, strlen(message));
            return;
        }
        lock_engine();
        last_word_delay_ms = value;
        apply_pending_line_locked(monotonic_ms());
        unlock_engine();
        respond_settings(client);
    } else if (strcmp(method, "POST") == 0 && strcmp(path, "/api/tick") == 0) {
#ifdef VF_DEMO_BUILD
        respond(client, 404, "application/json", "{\"error\":\"simulation disabled\"}", 31);
#else
        float confidence = 0.76f;
        if (body_length > 0 && !parse_confidence(body, body_length, &confidence)) {
            respond(client, 400, "application/json", "{\"error\":\"invalid confidence\"}", 30);
            return;
        }
        lock_engine();
        (void)vf_engine_tick(&engine, confidence);
        unlock_engine();
        respond_state(client, 200);
#endif
    } else if (strcmp(method, "POST") == 0 && strcmp(path, "/api/command") == 0) {
        vf_command command;
        if (body_is(body, body_length, "start")) command = VF_COMMAND_START;
        else if (body_is(body, body_length, "hold")) command = VF_COMMAND_HOLD;
        else if (body_is(body, body_length, "next-word")) command = VF_COMMAND_NEXT_WORD;
        else if (body_is(body, body_length, "previous-word")) command = VF_COMMAND_PREVIOUS_WORD;
        else if (body_is(body, body_length, "next-line")) command = VF_COMMAND_NEXT_LINE;
        else if (body_is(body, body_length, "previous-line")) command = VF_COMMAND_PREVIOUS_LINE;
        else if (body_is(body, body_length, "reset")) command = VF_COMMAND_RESET;
        else if (body_is(body, body_length, "lost")) command = VF_COMMAND_MARK_LOST;
        else if (body_is(body, body_length, "reacquire")) command = VF_COMMAND_REACQUIRE;
        else { respond(client, 400, "application/json", "{\"error\":\"unknown command\"}", 27); return; }
        if (command == VF_COMMAND_START || command == VF_COMMAND_REACQUIRE) {
            if (live_session == NULL || vf_live_start_capture(live_session) != 0) {
                const char *message = "{\"error\":\"microphone or model unavailable\"}";
                respond(client, 500, "application/json",
                        message, strlen(message));
                return;
            }
        } else {
            vf_live_stop_capture(live_session);
            if (command == VF_COMMAND_RESET) vf_live_reset(live_session);
        }
        lock_engine();
        clear_pending_line_locked();
        (void)vf_engine_command(&engine, command);
        unlock_engine();
        respond_state(client, 200);
    } else {
        respond(client, 404, "application/json", "{\"error\":\"not found\"}", 21);
    }
}

static void handle_client(vf_socket client) {
    char *request = (char *)malloc(REQUEST_CAPACITY + 1);
    if (request == NULL) return;
    size_t received = 0;
    size_t expected = 0;
    while (received < REQUEST_CAPACITY) {
#ifdef _WIN32
        int n = recv(client, request + received, (int)(REQUEST_CAPACITY - received), 0);
#else
        ssize_t n = recv(client, request + received, REQUEST_CAPACITY - received, 0);
#endif
        if (n <= 0) break;
        received += (size_t)n;
        request[received] = '\0';
        char *header_end = strstr(request, "\r\n\r\n");
        if (header_end != NULL) {
            size_t header_length = (size_t)(header_end + 4 - request);
            char *content_length = strstr(request, "Content-Length:");
            size_t body_length = content_length ? (size_t)strtoul(content_length + 15, NULL, 10) : 0;
            expected = header_length + body_length;
            if (received >= expected) break;
        }
    }
    request[received] = '\0';
    char method[12] = {0};
    char path[512] = {0};
    if (sscanf(request, "%11s %511s", method, path) != 2) {
        respond(client, 400, "text/plain", "bad request", 11);
        free(request);
        return;
    }
    char *query = strchr(path, '?');
    if (query != NULL) *query = '\0';
    char *header_end = strstr(request, "\r\n\r\n");
    const char *body = header_end ? header_end + 4 : "";
    size_t body_length = header_end ? received - (size_t)(body - request) : 0;
    if (strncmp(path, "/api/", 5) == 0) handle_api(client, method, path, body, body_length);
    else if (strcmp(method, "GET") == 0) serve_file(client, path);
    else respond(client, 404, "text/plain", "not found", 9);
    free(request);
}

int main(int argc, char **argv) {
    int port = 8787;
    const char *runtime_directory = NULL;
    const char *model_directory = NULL;
#ifdef VF_DEMO_BUILD
    int open_browser = 1;
#endif
    for (int i = 1; i < argc; ++i) {
        if (strcmp(argv[i], "--port") == 0 && i + 1 < argc) port = atoi(argv[++i]);
        else if (strcmp(argv[i], "--web") == 0 && i + 1 < argc) web_root = argv[++i];
        else if (strcmp(argv[i], "--runtime") == 0 && i + 1 < argc) runtime_directory = argv[++i];
        else if (strcmp(argv[i], "--model") == 0 && i + 1 < argc) model_directory = argv[++i];
#ifdef VF_DEMO_BUILD
        else if (strcmp(argv[i], "--no-open") == 0) open_browser = 0;
#endif
        else if (strcmp(argv[i], "--help") == 0) {
#ifdef VF_DEMO_BUILD
            printf("Usage: VoiceFollowingDemo [--port 8787] [--web directory] [--runtime directory] [--model directory] [--no-open]\n");
#else
            printf("Usage: vf_desktop [--port 8787] [--web web] [--runtime directory] [--model directory]\n");
#endif
            return 0;
        }
    }
    if (port < 1024 || port > 65535) {
        fprintf(stderr, "Invalid port\n");
        return 2;
    }
    if (socket_init() != 0) return 3;
    signal(SIGINT, on_signal);
    signal(SIGTERM, on_signal);
#ifndef _WIN32
    signal(SIGPIPE, SIG_IGN);
#endif
#ifdef _WIN32
    InitializeCriticalSection(&engine_lock);
#endif
    vf_engine_init(&engine);
    (void)vf_engine_load_text(&engine, demo_text, strlen(demo_text));

    char executable_directory[PATH_CAPACITY] = ".";
    char default_model_directory[PATH_CAPACITY] = "";
#ifdef _WIN32
    DWORD executable_length = GetModuleFileNameA(NULL, executable_directory,
                                                 (DWORD)sizeof(executable_directory));
    if (executable_length > 0u && executable_length < sizeof(executable_directory)) {
        char *slash = strrchr(executable_directory, '\\');
        if (slash != NULL) *slash = '\0';
    } else {
        strcpy(executable_directory, ".");
    }
#endif
    if (runtime_directory == NULL) runtime_directory = executable_directory;
    if (model_directory == NULL) {
        int path_length = snprintf(default_model_directory, sizeof(default_model_directory),
                                   "%s\\model\\vosk-model-small-it-0.22", executable_directory);
        if (path_length > 0 && (size_t)path_length < sizeof(default_model_directory)) {
            model_directory = default_model_directory;
        }
    }
    live_init_error[0] = '\0';
    if (model_directory == NULL ||
        vf_live_create(&live_session, runtime_directory, model_directory,
                       on_live_transcript, NULL,
                       live_init_error, sizeof(live_init_error)) != 0) {
        live_session = NULL;
    }
    if (live_session != NULL) (void)vf_live_set_grammar(live_session, demo_text, strlen(demo_text));

    vf_socket server = socket(AF_INET, SOCK_STREAM, 0);
    if (server == VF_INVALID_SOCKET) {
        vf_live_destroy(live_session);
#ifdef _WIN32
        DeleteCriticalSection(&engine_lock);
#endif
        socket_cleanup();
        return 4;
    }
    int reuse = 1;
    setsockopt(server, SOL_SOCKET, SO_REUSEADDR, (const char *)&reuse, sizeof(reuse));
    struct sockaddr_in address;
    memset(&address, 0, sizeof(address));
    address.sin_family = AF_INET;
    address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    address.sin_port = htons((uint16_t)port);
    if (bind(server, (struct sockaddr *)&address, sizeof(address)) != 0 || listen(server, 16) != 0) {
        fprintf(stderr, "Cannot listen on 127.0.0.1:%d\n", port);
        vf_close(server);
        vf_live_destroy(live_session);
#ifdef _WIN32
        DeleteCriticalSection(&engine_lock);
#endif
        socket_cleanup();
        return 5;
    }
    char local_url[64];
    (void)snprintf(local_url, sizeof(local_url), "http://127.0.0.1:%d", port);
#ifdef VF_DEMO_BUILD
    printf("Voice Following DEMO MODELLO LOCALE: %s\n", local_url);
    if (live_session != NULL) {
        printf("Microfono Windows + Vosk italiano pronti; premi Avvia per ascoltare.\n");
        printf("Baseline da parlato: nessun claim di accuratezza sul cantato.\n");
    } else {
        printf("MODELLO NON DISPONIBILE: %s\n", live_init_error);
    }
    printf("Serving UI from: %s\n", web_root != NULL ? web_root : "embedded assets");
#ifdef _WIN32
    if (open_browser) {
        HINSTANCE opened = ShellExecuteA(NULL, "open", local_url, NULL, NULL, SW_SHOWNORMAL);
        if ((INT_PTR)opened <= 32) fprintf(stderr, "Cannot open the default browser; use %s\n", local_url);
    }
#else
    (void)open_browser;
#endif
#else
    printf("Voice Following reference UI: %s\n", local_url);
    printf("Serving UI from: %s\n", web_root);
#endif
    fflush(stdout);
    while (running) {
        vf_socket client = accept(server, NULL, NULL);
        if (client == VF_INVALID_SOCKET) {
            if (!running) break;
            continue;
        }
        handle_client(client);
        vf_close(client);
    }
    vf_close(server);
    vf_live_destroy(live_session);
#ifdef _WIN32
    DeleteCriticalSection(&engine_lock);
#endif
    socket_cleanup();
    return 0;
}

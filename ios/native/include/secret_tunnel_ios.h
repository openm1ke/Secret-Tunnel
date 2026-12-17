#ifndef SECRET_TUNNEL_IOS_H
#define SECRET_TUNNEL_IOS_H
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Strings returned by these functions must be released with st_ios_free. */
char *st_ios_start(const char *config_json); /* "" on success, otherwise an error */
void st_ios_stop(void);
char *st_ios_status(void);
char *st_ios_probe(const char *config_json);
char *st_ios_generate_key(void);
char *st_ios_key_state(const char *path);
char *st_ios_key_unlock(const char *path, const char *phrase);
char *st_ios_key_forget(const char *fingerprint);
char *st_ios_enroll_password(const char *config_json, const char *password);
char *st_ios_install_agent(const char *config_json, const char *version, const char *archive_path);
char *st_ios_verify_release(const char *sums, const char *signature, const char *version);
char *st_ios_check(const char *config_json);
char *st_ios_transfer_export(const char *document_json);
char *st_ios_transfer_unlock(const char *payload, const char *code, int preview);
char *st_ios_drive_api(const char *config, const char *root, const char *request);
char *st_ios_drive_control(const char *root, const char *request);
char *st_ios_drive_transfer(const char *config, const char *root, uint64_t generation);
char *st_ios_drive(const char *config, const char *request, const char *root);
char *st_ios_terminal_open(const char *config, const char *request);
char *st_ios_terminal_action(const char *request);
char *st_ios_server_monitor(const char *config, int include_updates);
void st_ios_drive_tunnel_active(int active);
char *st_ios_drive_progress(int cancel);
// Callback runs on a Rust worker; copy borrowed UTF-8 before returning.
// Keep context alive until unobserve returns. Callback must only enqueue UI work.
uint64_t st_ios_drive_observe(const char *root, void (*callback)(const char *, void *), void *context);
void st_ios_drive_unobserve(uint64_t handle);
// Versioned session commands. Response strings are owned and use st_ios_free.
char *st_ios_session_api(const char *request);
// Borrowed UTF-8 on a Rust worker; enqueue only. Unobserve joins callbacks.
uint64_t st_ios_session_observe(void (*callback)(const char *, void *), void *context);
void st_ios_session_unobserve(uint64_t handle);
void st_ios_free(char *value);
// Run on a worker thread. Returned string must be released with st_ios_free.
char *st_ios_hosting(const char *request, const char *cache_dir, int vpn_active);

#ifdef __cplusplus
}
#endif

#endif

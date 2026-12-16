#pragma once

// Synchronous. Run on a worker queue and return the UTF-8 JSON buffer to Rust.
char * _Nonnull desk_call(const char * _Nonnull request);
void desk_free(char * _Nonnull reply);

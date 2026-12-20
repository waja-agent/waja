// macOS requires dynamic loading, after sandbox initialization in helpers.
// Use the shipped headers for all types and verify the library ABI before use.
#pragma once
#define CEF_API_VERSION 15800
#include "include/capi/cef_app_capi.h"
#include "include/capi/cef_browser_capi.h"
#include "include/cef_sandbox_mac.h"
#include <dlfcn.h>
#include <string.h>

#define CEF_LIBRARY "Chromium Embedded Framework.framework/Chromium Embedded Framework"
static void *loadCEF(const char *path) {
    void *library = dlopen(path, RTLD_LOCAL | RTLD_NOW);
    if (!library) return NULL;
    __typeof__(&cef_api_hash) api = dlsym(library, "cef_api_hash");
    const char *hash = api ? api(CEF_API_VERSION, 0) : NULL;
    return hash && !strcmp(hash, CEF_API_HASH_PLATFORM) ? library : NULL;
}

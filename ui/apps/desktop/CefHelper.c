#include "CefRuntime.h"
#include <mach-o/dyld.h>
#include <limits.h>
#include <stdio.h>

int main(int argc, char **argv) {
    char exe[PATH_MAX], framework[PATH_MAX], sandbox[PATH_MAX];
    uint32_t size = sizeof(exe);
    if (_NSGetExecutablePath(exe, &size)) return 1;
    char *end = strrchr(exe, '/');
    if (!end) return 1;
    *end = 0;
    if (snprintf(framework, PATH_MAX, "%s/../../../" CEF_LIBRARY, exe) >= PATH_MAX ||
        snprintf(sandbox, PATH_MAX, "%s/../../../Chromium Embedded Framework.framework/Libraries/libcef_sandbox.dylib", exe) >= PATH_MAX) return 1;
    void *lib = dlopen(sandbox, RTLD_LOCAL | RTLD_NOW);
    if (!lib) return 1;
    __typeof__(&cef_sandbox_initialize) start = dlsym(lib, "cef_sandbox_initialize");
    __typeof__(&cef_sandbox_destroy) destroy = dlsym(lib, "cef_sandbox_destroy");
    if (!start || !destroy) return 1;
    void *context = start(argc, argv);
    if (!context) return 1;
    void *cef = loadCEF(framework);
    __typeof__(&cef_execute_process) execute = cef ? dlsym(cef,"cef_execute_process") : NULL;
    cef_main_args_t args = { argc, argv };
    int code = execute ? execute(&args, NULL, NULL) : 1;
    destroy(context);
    return code;
}

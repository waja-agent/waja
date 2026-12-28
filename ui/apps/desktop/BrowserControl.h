// Included by Browser.m. One foreground pane, one action at a time.
// Only the fixed bundled script runs. No debugging port or page-facing API.
static __weak WajaBrowser *controlledPane;
static cef_registration_t *registration;
static NSNumber *ticket;
static BOOL openingTab, needsRead;
static int serial, awaiting;
static void (^completion)(NSDictionary *);

static void finishControl(BOOL ok, NSString *text) {
    if (!ticket) return;
    reply(@[ticket,@(ok),text]);
    completion = nil;
    ticket = nil;
    openingTab = NO;
    awaiting = 0;
}
static void detachControl(void) {
    // An "open" can arrive just before Rune dispatches the paired URL.
    // Keep that request alive while detaching the previous tab's observer.
    if (!openingTab) finishControl(NO,@"Browser tab changed. Read the visible page again.");
    needsRead = YES;
    DROP(registration);
    registration = NULL;
    controlledPane = nil;
}
static void methodResult(cef_dev_tools_message_observer_t *self, cef_browser_t *browser,
                         int number, int success, const void *bytes, size_t length) {
    DROP(browser);
    if (number != awaiting || !completion) return;
    NSData *data = success && length && length < 512*1024 ? [NSData dataWithBytes:bytes length:length] : nil;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (number != awaiting || !completion) return;
        NSDictionary *result = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
        void (^done)(NSDictionary *) = completion;
        completion = nil;
        if (!result || !controlledPane.visibleBrowser)
            finishControl(NO,@"Page changed or closed. Read the visible page again.");
        else done(result);
    });
}
static cef_dev_tools_message_observer_t agentObserver = {
    .base=STATIC_BASE(cef_dev_tools_message_observer_t),
    .on_dev_tools_method_result=methodResult
};
static void devMethod(NSString *method, NSDictionary *params, void (^done)(NSDictionary *)) {
    cef_browser_t *browser = controlledPane.visibleBrowser;
    cef_browser_host_t *host = browser ? browser->get_host(browser) : NULL;
    if (!host) { finishControl(NO,@"Browser not visible."); return; }
    if (!registration) registration = host->add_dev_tools_message_observer(host,&agentObserver);
    awaiting = ++serial;
    completion = done;
    NSDictionary *message = @{@"id":@(awaiting),@"method":method,@"params":params};
    NSData *data = [NSJSONSerialization dataWithJSONObject:message options:0 error:nil];
    if (!registration || !host->send_dev_tools_message(host,data.bytes,data.length))
        finishControl(NO,@"Chromium is unavailable.");
    DROP(host);
}

static void runControl(NSNumber *request, NSDictionary *args);
static void later(NSNumber *request, NSDictionary *args, int ms) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, ms*NSEC_PER_MSEC),dispatch_get_main_queue(),^{
        if (ticket == request) runControl(request,args);
    });
}
static void evaluateControl(NSNumber *request, NSNumber *world, NSDictionary *args) {
    static NSString *script;
    if (!script) {
        NSURL *file = [NSBundle.mainBundle URLForResource:@"BrowserControl" withExtension:@"js"];
        if (file) script = [NSString stringWithContentsOfURL:file encoding:NSUTF8StringEncoding error:nil];
    }
    if (!world || !script) { finishControl(NO,@"Browser script unavailable."); return; }
    NSData *json = [NSJSONSerialization dataWithJSONObject:args options:0 error:nil];
    NSString *input = [[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding];
    NSString *expr = [NSString stringWithFormat:@"(\n%@\n)(%@)",script,input];
    devMethod(@"Runtime.evaluate",@{@"expression":expr,@"contextId":world,@"returnByValue":@YES},^(NSDictionary *result){
        NSDictionary *value = result[@"result"][@"value"];
        if (![value isKindOfClass:NSDictionary.class]) {
            finishControl(NO,@"Page changed during the action. Read before retrying.");
        } else if (value[@"error"]) {
            finishControl(NO,value[@"error"]);
        } else if (value[@"done"]) {
            later(request,@{@"action":@"read"},550);
        } else {
            NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:nil];
            needsRead = NO;
            finishControl(YES,[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding]);
        }
    });
}
static void runControl(NSNumber *request, NSDictionary *args) {
    if (!controlledPane.visibleBrowser) {
        for (WajaBrowser *pane in panes) {
            if (!pane.visibleBrowser) continue;
            // The pane before may have gone without a word: as it is freed, the
            // weak pointer to it is empty already. What was read there is stale.
            if (registration) {
                DROP(registration);
                registration = NULL;
                needsRead = YES;
            }
            controlledPane = pane;
            break;
        }
    }
    cef_browser_t *browser = controlledPane.visibleBrowser;
    if (!browser || pendingURL || browser->is_loading(browser)) {
        later(request,args,100);
        return;
    }
    openingTab = NO;
    if (needsRead && ![args[@"action"] isEqual:@"read"]) {
        finishControl(NO,@"Active tab changed. Read the visible page first.");
        return;
    }
    devMethod(@"Page.getFrameTree",@{},^(NSDictionary *result){
        NSDictionary *frame = result[@"frameTree"][@"frame"];
        if (!frame[@"id"] || !webURL([NSURL URLWithString:frame[@"url"] ?: @""])) {
            finishControl(NO,@"Only HTTP(S) pages are available.");
            return;
        }
        devMethod(@"Page.createIsolatedWorld",@{@"frameId":frame[@"id"],@"worldName":@"WajaControls"},
                  ^(NSDictionary *context){ evaluateControl(request,context[@"executionContextId"],args); });
    });
}
static void control(NSArray *packet) {
    NSNumber *request = packet[0];
    if (packet[1] == NSNull.null) {
        if ([ticket isEqual:request]) finishControl(NO,@"Browser control stopped.");
        return;
    }
    NSDictionary *args = packet[1][@"browser"];
    if (!args || ![request isKindOfClass:NSNumber.class]) return;
    finishControl(NO,@"Replaced by another request.");
    ticket = request;
    BOOL open = [args[@"action"] isEqual:@"open"];
    openingTab = open;
    later(request,open ? @{@"action":@"read"} : args, open ? 450 : 50);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 12*NSEC_PER_SEC),dispatch_get_main_queue(),^{
        if (ticket == request) finishControl(NO,@"Browser not ready. Check for a system dialog or a loading page. Stop here and report this to the user. Do not retry or use terminal.");
    });
}

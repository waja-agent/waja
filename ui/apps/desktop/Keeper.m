// What only the signed app may ask of macOS: the key of the keeper in the Keychain of the user, a
// notification, and to begin when the user logs in. The Rust side asks over two pipes, a line of JSON each
// way, see src/native.rs.
//
// The key opens the way to every chat of the user, and what an agent runs is a program of the same user. So
// it is given only when this app was signed with a certificate, lets no foreign code in, and nothing of it
// was changed since. An app that was signed without a certificate gets no pipes, and its work ends with it.
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#import <ServiceManagement/ServiceManagement.h>
#import <UserNotifications/UserNotifications.h>
#include <fcntl.h>
#include <libproc.h>
#include <limits.h>
#include <pwd.h>
#include <sys/resource.h>
#include <unistd.h>

static NSString *const Identifier = @"app.waja.mac";
static NSString *const Service = @"app.waja.mac.keeper";
static NSString *const Agent = @"app.waja.keeper.plist";
static const char *const Requests = "WAJA_KEEPER_FD";
static const char *const Answers = "WAJA_KEEPER_REPLY_FD";

// ---- what is signed ----

static NSDictionary *signatureOf(SecStaticCodeRef code) {
    CFDictionaryRef found = NULL;
    SecCSFlags all = kSecCSSigningInformation | kSecCSRequirementInformation;
    if (SecCodeCopySigningInformation(code, all, &found) != errSecSuccess) return nil;
    return CFBridgingRelease(found);
}

/// Whether what runs under this signature is only what was signed: with a certificate, with the hardened
/// runtime, and without a right that lets others in.
static BOOL isClosed(NSDictionary *signature) {
    uint32_t flags = [signature[(__bridge id)kSecCodeInfoFlags] unsignedIntValue];
#ifndef WAJA_TEST_SIGNATURE
    if (flags & kSecCodeSignatureAdhoc) return NO;
    if (![signature[(__bridge id)kSecCodeInfoCertificates] count]) return NO;
#endif
    if (!(flags & kSecCodeSignatureRuntime)) return NO;
    NSDictionary *rights = signature[(__bridge id)kSecCodeInfoEntitlementsDict];
    for (NSString *right in @[
             @"com.apple.security.get-task-allow",
             @"com.apple.security.cs.disable-library-validation",
             @"com.apple.security.cs.allow-dyld-environment-variables",
             @"com.apple.security.cs.disable-executable-page-protection",
         ])
        if ([rights[right] boolValue]) return NO;
    return YES;
}

static SecStaticCodeRef copyOwnCode(void) {
    SecCodeRef own = NULL;
    SecStaticCodeRef code = NULL;
    if (SecCodeCopySelf(kSecCSDefaultFlags, &own) != errSecSuccess) return NULL;
    if (SecCodeCopyStaticCode(own, kSecCSDefaultFlags, &code) != errSecSuccess) code = NULL;
    CFRelease(own);
    return code;
}

/// Whether this is the program of the app, signed as it has to be. What lies beside it is not looked at yet.
static BOOL mayHaveKey(void) {
    SecStaticCodeRef code = copyOwnCode();
    if (!code) return NO;
    NSDictionary *signature = signatureOf(code);
    CFRelease(code);
    return isClosed(signature) && [signature[(__bridge id)kSecCodeInfoIdentifier] isEqual:Identifier];
}

/// The bundle that this program really is in, as the system knows it. What the program was called by may lead
/// there from a folder with other files beside it.
static NSString *bundle(void) {
    char path[PROC_PIDPATHINFO_MAXSIZE], real[PATH_MAX];
    if (proc_pidpath(getpid(), path, sizeof path) <= 0 || !realpath(path, real)) return nil;
    NSString *program = @(real), *inside = @"/Contents/MacOS/Waja";
    return [program hasSuffix:inside] ? [program substringToIndex:program.length - inside.length] : nil;
}

static NSString *helper(void) {
    return [bundle() stringByAppendingPathComponent:@"Contents/Helpers/waja"];
}

/// The `waja` of the app, as its signature names it, when it is as it was signed. Another file has another name.
static NSData *programOf(void) {
    if (!helper()) return nil;
    NSURL *url = [NSURL fileURLWithPath:helper() isDirectory:NO];
    SecStaticCodeRef code = NULL;
    if (SecStaticCodeCreateWithPath((__bridge CFURLRef)url, kSecCSDefaultFlags, &code) != errSecSuccess) return nil;
    SecCSFlags flags = kSecCSCheckAllArchitectures | kSecCSStrictValidate;
    NSDictionary *signature = SecStaticCodeCheckValidity(code, flags, NULL) == errSecSuccess ? signatureOf(code) : nil;
    CFRelease(code);
    return isClosed(signature) ? signature[(__bridge id)kSecCodeInfoUnique] : nil;
}

/// The program that gets the key, as it was when the whole bundle was checked.
static NSData *ownProgram;

/// Whether every file of the bundle is as it was signed. It reads all of them.
static BOOL isWhole(void) {
    NSData *program = programOf();
    if (!program) return NO;
    NSURL *url = [NSURL fileURLWithPath:bundle() isDirectory:YES];
    SecStaticCodeRef code = NULL;
    if (SecStaticCodeCreateWithPath((__bridge CFURLRef)url, kSecCSDefaultFlags, &code) != errSecSuccess) return NO;
    SecCSFlags flags = kSecCSCheckAllArchitectures | kSecCSCheckNestedCode | kSecCSStrictValidate;
    BOOL whole = SecStaticCodeCheckValidity(code, flags, NULL) == errSecSuccess;
    CFRelease(code);
    ownProgram = program;
    return whole;
}

// ---- the key ----

// The item is in the login keychain, where a list says which programs get what it holds: here only this app,
// as it is signed. The other keychain of macOS needs a right that comes with a profile of Apple. The calls for
// such a list are old, and have no others in their place.
//
// Three things are not left to chance, as every program of the user has a say in them:
// - which keychain it is. Anybody can make one, whose password they know, and have the system look there first.
// - whose key it is. A copy of the app, signed as the app is, gets what the item holds. In a folder of somebody
//   else the `waja` beside it can be swapped at any time, also in the moment after it was looked at. So the item
//   says for which bundle the key was made, and another one takes it for a foreign one. Who can write into the
//   bundle of the user has the `waja` of every chat anyway.
// - which program gets it. The Rust side starts the one that is named with the key.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"

/// The keychain that opens when the user logs in, where it always is. The user is looked up, as a variable may
/// name another folder.
static SecKeychainRef copyLogin(void) {
    struct passwd *user = getpwuid(getuid());
    SecKeychainRef keychain = NULL;
    if (!user || !user->pw_dir) return NULL;
    NSString *path = [@(user->pw_dir) stringByAppendingPathComponent:@"Library/Keychains/login.keychain-db"];
    return SecKeychainOpen(path.fileSystemRepresentation, &keychain) == errSecSuccess ? keychain : NULL;
}

static NSMutableDictionary *itemOf(NSString *home) {
    return [@{
        (__bridge id)kSecClass : (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService : Service,
        (__bridge id)kSecAttrAccount : home,
        (__bridge id)kSecUseDataProtectionKeychain : @NO,
    } mutableCopy];
}

enum { KeyLength = 32 };

static OSStatus readKey(id keychain, NSString *home, NSData **key) {
    NSMutableDictionary *query = itemOf(home);
    query[(__bridge id)kSecMatchSearchList] = @[ keychain ];
    query[(__bridge id)kSecReturnData] = @YES;
    CFTypeRef found = NULL;
    OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &found);
    if (status != errSecSuccess) return status;
    NSData *kept = CFBridgingRelease(found);
    if (kept.length <= KeyLength) return errSecAuthFailed;
    NSData *made = [kept subdataWithRange:NSMakeRange(KeyLength, kept.length - KeyLength)];
    if (![made isEqual:[bundle() dataUsingEncoding:NSUTF8StringEncoding]]) return errSecAuthFailed;
    *key = [kept subdataWithRange:NSMakeRange(0, KeyLength)];
    return errSecSuccess;
}

static OSStatus forgetKey(id keychain, NSString *home) {
    NSMutableDictionary *query = itemOf(home);
    query[(__bridge id)kSecMatchSearchList] = @[ keychain ];
    return SecItemDelete((__bridge CFDictionaryRef)query);
}

static OSStatus makeKey(id keychain, NSString *home, NSData **key) {
    NSMutableData *made = [NSMutableData dataWithLength:KeyLength];
    if (SecRandomCopyBytes(kSecRandomDefault, made.length, made.mutableBytes) != errSecSuccess) return errSecIO;
    NSMutableData *kept = [made mutableCopy];
    [kept appendData:[bundle() dataUsingEncoding:NSUTF8StringEncoding]];
    SecAccessRef access = NULL;
    OSStatus status = SecAccessCreate(CFSTR("Waja"), NULL, &access); // NULL: this program and no other
    if (status != errSecSuccess) return status;
    NSMutableDictionary *item = itemOf(home);
    item[(__bridge id)kSecUseKeychain] = keychain;
    item[(__bridge id)kSecAttrLabel] = @"Waja";
    item[(__bridge id)kSecAttrAccess] = CFBridgingRelease(access);
    item[(__bridge id)kSecValueData] = kept;
    status = SecItemAdd((__bridge CFDictionaryRef)item, NULL);
    if (status == errSecSuccess) *key = made;
    return status;
}

/// The system may not ask the user meanwhile. The question would come for an item that another program has put
/// there too, and a yes would let the app take the key of that program for its own.
static NSDictionary *keyFor(NSDictionary *request) {
    NSString *home = request[@"home"];
    if (![home isKindOfClass:NSString.class] || !home.length) return @{@"denied" : @0};
    // it is looked at each time, as it may be started long after the app
    if (![ownProgram isEqual:programOf()]) return @{@"denied" : @0};
    id keychain = CFBridgingRelease(copyLogin());
    if (!keychain) return @{@"denied" : @(errSecNoSuchKeychain)};
    Boolean asks = true;
    SecKeychainGetUserInteractionAllowed(&asks);
    SecKeychainSetUserInteractionAllowed(false);
    NSData *key = nil;
    OSStatus status = errSecItemNotFound;
    if ([request[@"new"] isEqual:@YES]) {
        status = forgetKey(keychain, home);
        if (status == errSecSuccess) status = errSecItemNotFound;
    } else {
        status = readKey(keychain, home, &key);
    }
    if (status == errSecItemNotFound) status = makeKey(keychain, home, &key);
    SecKeychainSetUserInteractionAllowed(asks);
    if (status != errSecSuccess) return @{@"denied" : @(status)};
    NSMutableString *text = [NSMutableString stringWithCapacity:64];
    const uint8_t *bytes = key.bytes;
    for (NSUInteger at = 0; at < key.length; at++) [text appendFormat:@"%02x", bytes[at]];
    return @{@"key" : text, @"program" : helper()};
}

#pragma clang diagnostic pop

// ---- the rest ----

/// Shows a text in place of the last one. Whether it may was asked while the app was open: a question that
/// comes when nobody looks is soon a no.
static BOOL notify(NSString *text) {
    if (![text isKindOfClass:NSString.class] || !text.length) return NO;
    UNUserNotificationCenter *center = UNUserNotificationCenter.currentNotificationCenter;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    __block BOOL shown = NO;
    [center getNotificationSettingsWithCompletionHandler:^(UNNotificationSettings *settings) {
        if (settings.authorizationStatus != UNAuthorizationStatusAuthorized) {
            dispatch_semaphore_signal(done);
            return;
        }
        UNMutableNotificationContent *content = [UNMutableNotificationContent new];
        content.title = @"Waja";
        content.body = text;
        content.sound = UNNotificationSound.defaultSound;
        UNNotificationRequest *request = [UNNotificationRequest requestWithIdentifier:Service content:content trigger:nil];
        [center addNotificationRequest:request withCompletionHandler:^(NSError *error) {
            shown = !error;
            dispatch_semaphore_signal(done);
        }];
    }];
    dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC));
    return shown;
}

static void askToNotify(void) {
    UNAuthorizationOptions options = UNAuthorizationOptionAlert | UNAuthorizationOptionSound;
    [UNUserNotificationCenter.currentNotificationCenter
        requestAuthorizationWithOptions:options
                      completionHandler:^(BOOL granted, NSError *error) { (void)granted, (void)error; }];
}

/// Whether the user has said by now if Waja may notify. A system that does not tell is not waited for.
static BOOL notifyAnswered(void) {
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    __block BOOL answered = YES;
    [UNUserNotificationCenter.currentNotificationCenter
        getNotificationSettingsWithCompletionHandler:^(UNNotificationSettings *settings) {
            answered = settings.authorizationStatus != UNAuthorizationStatusNotDetermined;
            dispatch_semaphore_signal(done);
        }];
    if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC))) return YES;
    return answered;
}

static NSDictionary *login(id on) {
    SMAppService *agent = [SMAppService agentServiceWithPlistName:Agent];
    NSError *error = nil;
    if ([on isEqual:@YES] && agent.status != SMAppServiceStatusEnabled) [agent registerAndReturnError:&error];
    if ([on isEqual:@NO] && agent.status != SMAppServiceStatusNotRegistered) [agent unregisterAndReturnError:&error];
    if ([on isEqual:@YES] && agent.status == SMAppServiceStatusRequiresApproval) return @{@"no" : @"approval"};
    if (error) return @{@"no" : error.localizedDescription ?: @""};
    return @{@"on" : @(agent.status == SMAppServiceStatusEnabled)};
}

// ---- the pipes ----

static NSDictionary *answerTo(NSDictionary *request) {
    static BOOL whole = NO; // only one thread comes here
    if (request[@"hello"]) {
        unsetenv(Requests);
        unsetenv(Answers);
        whole = isWhole();
        return @{@"ok" : @(whole)};
    }
    if (!whole) return @{@"ok" : @NO};
    if ([request[@"key"] isKindOfClass:NSDictionary.class]) return keyFor(request[@"key"]);
    if ([request[@"notify"] isKindOfClass:NSDictionary.class]) return @{@"ok" : @(notify(request[@"notify"][@"text"]))};
    if (request[@"ask_to_notify"]) {
        askToNotify();
        return @{@"ok" : @YES};
    }
    if (request[@"notify_answered"]) return @{@"ok" : @(notifyAnswered())};
    if ([request[@"login"] isKindOfClass:NSDictionary.class]) return login(request[@"login"][@"on"]);
    return @{@"ok" : @NO};
}

static void serve(int from, int to) {
    FILE *requests = fdopen(from, "r");
    char *line = NULL;
    size_t room = 0;
    ssize_t length;
    while (requests && (length = getline(&line, &room, requests)) > 0) {
        @autoreleasepool {
            NSData *data = [NSData dataWithBytes:line length:(NSUInteger)length];
            NSDictionary *request = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
            if (![request isKindOfClass:NSDictionary.class]) continue;
            NSMutableDictionary *answer = [answerTo(request) mutableCopy];
            answer[@"n"] = request[@"n"] ?: @0;
            NSMutableData *said = [[NSJSONSerialization dataWithJSONObject:answer options:0 error:nil] mutableCopy];
            [said appendBytes:"\n" length:1];
            if (write(to, said.bytes, said.length) != (ssize_t)said.length) return;
        }
    }
}

__attribute__((constructor)) static void beginKeeper(void) {
    // whoever started the app could have named pipes of their own, with a key of their own
    unsetenv(Requests);
    unsetenv(Answers);
    if (!mayHaveKey()) return;
    // what is in the memory is not written to a file when this program is made to break down
    struct rlimit core;
    if (!getrlimit(RLIMIT_CORE, &core)) {
        core.rlim_cur = 0;
        setrlimit(RLIMIT_CORE, &core);
    }
    int requests[2], answers[2];
    if (pipe(requests)) return;
    if (pipe(answers)) {
        close(requests[0]);
        close(requests[1]);
        return;
    }
    // nothing that the app starts gets them, nor what an agent runs there
    int all[] = {requests[0], requests[1], answers[0], answers[1]};
    for (int at = 0; at < 4; at++) fcntl(all[at], F_SETFD, FD_CLOEXEC);
    setenv(Requests, @(requests[1]).stringValue.UTF8String, 1);
    setenv(Answers, @(answers[0]).stringValue.UTF8String, 1);
    int from = requests[0], to = answers[1];
    [NSThread detachNewThreadWithBlock:^{ serve(from, to); }];
}

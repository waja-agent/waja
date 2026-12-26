// The native part of the keeper in a small bundle, with a Keychain that is played here: nothing of the user is
// touched. The script that builds it also swaps files in the bundle, see scripts/keeper-test.sh.
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <sys/stat.h>

static NSMutableDictionary *item;
static OSStatus refuses;
static Boolean mayAsk = true;
static int looks;
static NSString *keychain; // the path of the one that was opened

/// Whether only that one is looked into. Without this the system goes through a list that anybody can change.
static void stays(CFDictionaryRef query, CFStringRef where) {
    id named = ((__bridge NSDictionary *)query)[(__bridge id)where];
    if ([named isKindOfClass:NSArray.class]) named = [named count] == 1 ? [named firstObject] : nil;
    if (!keychain || ![named isEqual:keychain]) abort();
}
static OSStatus fakeOpen(const char *path, SecKeychainRef *opened) {
    keychain = @(path);
    *opened = (SecKeychainRef)CFBridgingRetain(keychain);
    return errSecSuccess;
}
static OSStatus fakeCopy(CFDictionaryRef query, CFTypeRef *found) {
    NSDictionary *asked = (__bridge NSDictionary *)query;
    looks++;
    stays(query, kSecMatchSearchList);
    if (mayAsk) abort(); // the user could be asked
    if (refuses) return refuses;
    if (!item || ![item[(__bridge id)kSecAttrAccount] isEqual:asked[(__bridge id)kSecAttrAccount]]) return errSecItemNotFound;
    *found = CFBridgingRetain(item[(__bridge id)kSecValueData]);
    return errSecSuccess;
}
static OSStatus fakeAdd(CFDictionaryRef added, CFTypeRef *found) {
    (void)found;
    stays(added, kSecUseKeychain);
    if (mayAsk) abort();
    if (item) return errSecDuplicateItem;
    item = [(__bridge NSDictionary *)added mutableCopy];
    return errSecSuccess;
}
static OSStatus fakeDelete(CFDictionaryRef query) {
    stays(query, kSecMatchSearchList);
    if (mayAsk) abort();
    refuses = 0;
    OSStatus status = item ? errSecSuccess : errSecItemNotFound;
    item = nil;
    return status;
}
static OSStatus fakeMayAsk(Boolean may) {
    mayAsk = may;
    return errSecSuccess;
}
static OSStatus fakeAsks(Boolean *may) {
    *may = mayAsk;
    return errSecSuccess;
}
#define SecKeychainOpen fakeOpen
#define SecItemCopyMatching fakeCopy
#define SecItemAdd fakeAdd
#define SecItemDelete fakeDelete
#define SecKeychainSetUserInteractionAllowed fakeMayAsk
#define SecKeychainGetUserInteractionAllowed fakeAsks
#import "../Keeper.m"

static int failed;
static void check(BOOL right, NSString *what) {
    if (!right) failed++;
    fprintf(stderr, "%s %s\n", right ? "PASS" : "FAIL", what.UTF8String);
}

static int requests = -1;
static FILE *answers;

static NSDictionary *ask(NSString *what, NSDictionary *value) {
    static int number;
    NSData *line = [NSJSONSerialization dataWithJSONObject:@{@"n" : @(++number), what : value} options:0 error:nil];
    write(requests, line.bytes, line.length);
    write(requests, "\n", 1);
    char *text = NULL;
    size_t room = 0;
    ssize_t length = getline(&text, &room, answers);
    NSData *data = [NSData dataWithBytesNoCopy:text length:(NSUInteger)MAX(length, 0) freeWhenDone:YES];
    NSDictionary *answer = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    check([answer[@"n"] isEqual:@(number)], [what stringByAppendingString:@" is answered under its number"]);
    return answer;
}

/// `none`: the app has to get no pipes. `changed`: it gets them, and nothing else. `whole <bundle> <file>`: it
/// gets a key for the waja of that bundle, until that file has been put in its place.
int main(int argc, const char *argv[]) {
    @autoreleasepool {
        NSString *mode = argc > 1 ? @(argv[1]) : @"";
        const char *to = getenv(Requests), *from = getenv(Answers);
        if ([mode isEqual:@"none"]) {
            check(!to && !from, @"there are no pipes, and none that somebody else has named");
            return failed;
        }
        check(to && from, @"there are pipes");
        if (!to || !from) return 1;
        requests = atoi(to);
        answers = fdopen(atoi(from), "r");
        for (int fd = 3; fd < 64; fd++) {
            int flags = fcntl(fd, F_GETFD);
            struct stat about;
            if (flags != -1 && !fstat(fd, &about) && S_ISFIFO(about.st_mode))
                check(flags & FD_CLOEXEC, [NSString stringWithFormat:@"pipe %d stays in this process", fd]);
        }
        NSDictionary *home = @{@"home" : @"/Users/me/.waja", @"new" : @NO};
        check(!ask(@"key", home)[@"key"], @"there is no key before the bundle was checked");
        BOOL whole = [ask(@"hello", @{})[@"ok"] boolValue];
        check(!getenv(Requests) && !getenv(Answers), @"the names are gone");
        if ([mode isEqual:@"changed"]) {
            check(!whole, @"a changed file is found");
            check(!ask(@"key", home)[@"key"] && !looks, @"and nobody looks into the Keychain");
            return failed;
        }
        check(whole, @"the bundle is whole");
        struct rlimit core;
        check(!getrlimit(RLIMIT_CORE, &core) && !core.rlim_cur, @"its memory is written to no file");
        NSString *own = @(argv[2]);
        NSString *helper = [own stringByAppendingPathComponent:@"Contents/Helpers/waja"];

        NSDictionary *answer = ask(@"key", home);
        NSString *key = answer[@"key"];
        check(key.length == 64, @"a key is made");
        check([answer[@"program"] isEqual:helper], @"for the waja of the bundle that was looked at");
        check([keychain hasSuffix:@"/Library/Keychains/login.keychain-db"], @"it is in the login keychain");
        check(![keychain hasPrefix:@(getenv("HOME"))], @"and no variable says where that is");
        check([item[(__bridge id)kSecAttrService] isEqual:@"app.waja.mac.keeper"], @"under the name of the keeper");
        check([item[(__bridge id)kSecAttrAccount] isEqual:@"/Users/me/.waja"], @"and of its home");
        check(item[(__bridge id)kSecAttrAccess] != nil, @"with a list of who may have it");
        check(!item[(__bridge id)kSecAttrSynchronizable], @"for this Mac only");
        check([ask(@"key", home)[@"key"] isEqual:key], @"it stays the same");
        check(mayAsk, @"the rest of the app may ask the user as before");
        NSString *next = ask(@"key", @{@"home" : @"/Users/me/.waja", @"new" : @YES})[@"key"];
        check(next.length == 64 && ![next isEqual:key], @"a new one takes its place");
        // a copy of the app is signed as well as this one, and gets what the item holds
        NSMutableData *kept = [item[(__bridge id)kSecValueData] mutableCopy];
        [kept appendData:[@".copy" dataUsingEncoding:NSUTF8StringEncoding]];
        item[(__bridge id)kSecValueData] = kept;
        check([ask(@"key", home)[@"denied"] isEqual:@(errSecAuthFailed)], @"one made for another bundle is not taken");
        item[(__bridge id)kSecValueData] = [kept subdataWithRange:NSMakeRange(0, 32)];
        check([ask(@"key", home)[@"denied"] isEqual:@(errSecAuthFailed)], @"nor one made for none");
        refuses = errSecAuthFailed;
        check([ask(@"key", home)[@"denied"] isEqual:@(errSecAuthFailed)], @"one of someone else is not taken");
        check([ask(@"key", @{@"home" : @"/Users/me/.waja", @"new" : @YES})[@"key"] length] == 64, @"but replaced");
        check(ask(@"key", @{@"home" : @""})[@"denied"] != nil, @"a key is for a home");
        check([ask(@"what", @{})[@"ok"] isEqual:@NO], @"what is not known does nothing");

        [NSFileManager.defaultManager removeItemAtPath:helper error:nil];
        [NSFileManager.defaultManager copyItemAtPath:@(argv[3]) toPath:helper error:nil];
        looks = 0;
        check(!ask(@"key", home)[@"key"] && !looks, @"a waja that was swapped since gets none");
    }
    return failed;
}

#import <UIKit/UIKit.h>
#import <AVFoundation/AVFoundation.h>
#import <AudioToolbox/AudioToolbox.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <React/RCTBridgeModule.h>
#import <React/RCTUtils.h>
#include <sys/stat.h>
#include <unistd.h>
#include <errno.h>

#import <CommonCrypto/CommonDigest.h>

@interface ClaroraMediaHash : NSObject <NSURLSessionDataDelegate>
- (void)start:(NSURLRequest *)request size:(long long)size
      resolve:(RCTPromiseResolveBlock)resolve reject:(RCTPromiseRejectBlock)reject
      cleanup:(dispatch_block_t)cleanup;
- (void)cancel;
@end

@implementation ClaroraMediaHash {
  CC_SHA256_CTX _hash;
  long long _size;
  long long _received;
  BOOL _differentSize;
  NSURLSession *_session;
  NSURLSessionDataTask *_task;
  RCTPromiseResolveBlock _resolve;
  RCTPromiseRejectBlock _reject;
  dispatch_block_t _cleanup;
}
- (void)start:(NSURLRequest *)request size:(long long)size
      resolve:(RCTPromiseResolveBlock)resolve reject:(RCTPromiseRejectBlock)reject
      cleanup:(dispatch_block_t)cleanup
{
  _size = size;
  _resolve = [resolve copy];
  _reject = [reject copy];
  _cleanup = [cleanup copy];
  CC_SHA256_Init(&_hash);
  NSURLSessionConfiguration *config = NSURLSessionConfiguration.ephemeralSessionConfiguration;
  config.timeoutIntervalForRequest = 20;
  config.timeoutIntervalForResource = 1800;
  _session = [NSURLSession sessionWithConfiguration:config delegate:self delegateQueue:nil];
  _task = [_session dataTaskWithRequest:request];
  [_task resume];
}
- (void)cancel { [_task cancel]; }
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
  willPerformHTTPRedirection:(NSHTTPURLResponse *)response newRequest:(NSURLRequest *)request
  completionHandler:(void (^)(NSURLRequest *))complete
{
  complete(nil);
}
- (void)URLSession:(NSURLSession *)session dataTask:(NSURLSessionDataTask *)task
    didReceiveResponse:(NSURLResponse *)response
    completionHandler:(void (^)(NSURLSessionResponseDisposition))complete
{
  if (![(NSHTTPURLResponse *)response isKindOfClass:NSHTTPURLResponse.class] ||
      ((NSHTTPURLResponse *)response).statusCode != 200) {
    complete(NSURLSessionResponseCancel);
    return;
  }
  _differentSize = response.expectedContentLength >= 0 && response.expectedContentLength != _size;
  complete(_differentSize ? NSURLSessionResponseCancel : NSURLSessionResponseAllow);
}
- (void)URLSession:(NSURLSession *)session dataTask:(NSURLSessionDataTask *)task didReceiveData:(NSData *)bytes
{
  _received += bytes.length;
  if (_received > _size) {
    _differentSize = YES;
    [task cancel];
    return;
  }
  CC_SHA256_Update(&_hash, bytes.bytes, (CC_LONG)bytes.length);
}
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task didCompleteWithError:(NSError *)error
{
  if (_differentSize || (!error && _received != _size)) {
    _resolve(nil);
  } else if (error) {
    _reject(@"media_hash_failed", @"Could not verify the backed-up media", error);
  } else {
    unsigned char digest[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256_Final(digest, &_hash);
    NSMutableString *text = [NSMutableString stringWithCapacity:CC_SHA256_DIGEST_LENGTH * 2];
    for (unsigned char byte : digest) [text appendFormat:@"%02x", byte];
    _resolve(text);
  }
  _cleanup();
  [_session finishTasksAndInvalidate];
}
@end

@interface RNIOSFilePicker : NSObject <RCTBridgeModule, UIDocumentPickerDelegate>
@property(nonatomic, strong) NSMutableDictionary<NSString *, ClaroraMediaHash *> *hashTasks;
@property(nonatomic, copy) RCTPromiseResolveBlock resolve;
@property(nonatomic, copy) RCTPromiseRejectBlock reject;
@end

@implementation RNIOSFilePicker
RCT_EXPORT_MODULE();
+ (BOOL)requiresMainQueueSetup { return YES; }
- (dispatch_queue_t)methodQueue { return dispatch_get_main_queue(); }
RCT_EXPORT_METHOD(hashRemoteMedia:(NSString *)token url:(NSString *)url
                  headers:(NSDictionary<NSString *, NSString *> *)headers size:(double)size
                  resolver:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  NSURL *target = [NSURL URLWithString:url];
  if (![target.scheme isEqualToString:@"https"] || size <= 0) {
    reject(@"media_hash_failed", @"Invalid media request", nil);
    return;
  }
  NSMutableURLRequest *request = [NSMutableURLRequest requestWithURL:target];
  request.allHTTPHeaderFields = headers;
  [request setValue:@"identity" forHTTPHeaderField:@"Accept-Encoding"];
  if (!self.hashTasks) self.hashTasks = [NSMutableDictionary dictionary];
  ClaroraMediaHash *hash = [ClaroraMediaHash new];
  self.hashTasks[token] = hash;
  __weak RNIOSFilePicker *owner = self;
  [hash start:request size:(long long)size resolve:resolve reject:reject cleanup:^{
    dispatch_async(dispatch_get_main_queue(), ^{ [owner.hashTasks removeObjectForKey:token]; });
  }];
}
RCT_EXPORT_METHOD(cancelRemoteMediaHash:(NSString *)token) { [self.hashTasks[token] cancel]; }
RCT_EXPORT_METHOD(inspectOrReleaseMedia:(NSString *)path
                  expected:(NSString *)expected
                  installFrom:(NSString *)installFrom
                  resolver:(RCTPromiseResolveBlock)resolve
                  rejecter:(RCTPromiseRejectBlock)reject)
{
  static dispatch_queue_t mediaQueue;
  static dispatch_once_t once;
  dispatch_once(&once, ^{ mediaQueue = dispatch_queue_create("com.clarora.media", DISPATCH_QUEUE_SERIAL); });
  dispatch_async(mediaQueue, ^{
    NSFileManager *files = [NSFileManager defaultManager];
    for (NSNumber *value in @[@(NSDocumentDirectory), @(NSCachesDirectory)]) {
      NSURL *root = [files URLsForDirectory:(NSSearchPathDirectory)value.unsignedIntegerValue
                                inDomains:NSUserDomainMask].firstObject;
      NSString *prefix = [root.path stringByAppendingString:@"/"];
      NSString *realRoot = root.URLByResolvingSymlinksInPath.path;
      if (![path hasPrefix:prefix]) prefix = [realRoot stringByAppendingString:@"/"];
      if (![path hasPrefix:prefix]) continue;
      NSArray<NSString *> *parts = [[path substringFromIndex:prefix.length] componentsSeparatedByString:@"/"];
      NSString *current = realRoot;
      for (NSUInteger index = 0; index < parts.count; index++) {
        NSString *part = parts[index];
        if (!part.length || [part isEqualToString:@"."] || [part isEqualToString:@".."]) break;
        current = [current stringByAppendingPathComponent:part];
        struct stat info;
        if (lstat(current.fileSystemRepresentation, &info) != 0) {
          if (errno != ENOENT) break;
          if (!installFrom) {
            if (!expected) { resolve(nil); return; }
            break;
          }
          if (index + 1 < parts.count) {
            if (mkdir(current.fileSystemRepresentation, S_IRWXU) != 0 ||
                lstat(current.fileSystemRepresentation, &info) != 0) break;
          } else {
            NSURL *documents = [files URLsForDirectory:NSDocumentDirectory inDomains:NSUserDomainMask].firstObject;
            NSString *sourcePrefix = [documents.URLByResolvingSymlinksInPath.path stringByAppendingString:@"/Clarora/RestoreMedia/"];
            struct stat source;
            if (![installFrom hasPrefix:sourcePrefix] ||
                lstat(installFrom.fileSystemRepresentation, &source) != 0 || !S_ISREG(source.st_mode) ||
                link(installFrom.fileSystemRepresentation, current.fileSystemRepresentation) != 0) break;
            resolve(nil);
            return;
          }
        }
        if (index + 1 < parts.count) {
          if (!S_ISDIR(info.st_mode)) break;
          continue;
        }
        if (installFrom || !S_ISREG(info.st_mode)) break;
        NSSet *extensions = [NSSet setWithArray:@[@"mp3", @"m4a", @"m4b", @"wav", @"aac", @"flac", @"ogg",
            @"opus", @"aif", @"aiff", @"caf", @"wma", @"amr", @"mp4", @"webm", @"mka"]];
        BOOL restoredAttachment = parts.count >= 4 && [parts[0] isEqualToString:@"Clarora"] &&
            [parts[1] isEqualToString:@"Restore"] && [parts[parts.count - 2] isEqualToString:@"attachments"] &&
            [part rangeOfString:@"^media_[0-9]+$" options:NSRegularExpressionSearch].location != NSNotFound;
        BOOL canRelease = restoredAttachment || [extensions containsObject:part.pathExtension.lowercaseString];
        NSString *stamp = [NSString stringWithFormat:@"%lld:%llu:%lld:%lld:%ld:%lld:%ld",
            (long long)info.st_dev, (unsigned long long)info.st_ino, (long long)info.st_size,
            (long long)info.st_mtimespec.tv_sec, info.st_mtimespec.tv_nsec,
            (long long)info.st_ctimespec.tv_sec, info.st_ctimespec.tv_nsec];
        if (expected && (!canRelease || info.st_nlink != 1 || ![expected isEqualToString:stamp] || unlink(current.fileSystemRepresentation) != 0)) break;
        resolve(@{@"path": current, @"stamp": stamp, @"bytes": @(info.st_size), @"links": @(info.st_nlink), @"canRelease": @(canRelease)});
        return;
      }
    }
    reject(@"media_release_unsafe", @"Local media is protected, in use, or has changed", nil);
  });
}
RCT_EXPORT_METHOD(pickFile:(NSDictionary *)options resolver:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  if (self.resolve) { reject(@"picker_busy", @"请先完成当前文件选择", nil); return; }
  UIViewController *presenter = RCTPresentedViewController();
  if (!presenter) { reject(@"picker_unavailable", @"无法打开文件选择器", nil); return; }
  NSString *mime = options[@"type"];
  UTType *type = UTTypeData;
  if ([mime hasPrefix:@"audio/"]) type = UTTypeAudio;
  else if ([mime hasPrefix:@"image/"]) type = UTTypeImage;
  else if (mime.length && ![mime isEqualToString:@"*/*"]) type = [UTType typeWithMIMEType:mime] ?: UTTypeData;
  self.resolve = resolve;
  self.reject = reject;
  // Import a copy: URLs from iCloud/other providers must not outlive their access grant.
  UIDocumentPickerViewController *picker = [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[type] asCopy:YES];
  picker.delegate = self;
  picker.allowsMultipleSelection = NO;
  [presenter presentViewController:picker animated:YES completion:nil];
}
- (void)documentPicker:(UIDocumentPickerViewController *)controller didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls
{
  NSURL *source = urls.firstObject;
  if (!source) { [self documentPickerWasCancelled:controller]; return; }
  BOOL access = [source startAccessingSecurityScopedResource];
  NSURL *directory = [[[NSFileManager defaultManager] URLsForDirectory:NSCachesDirectory inDomains:NSUserDomainMask].firstObject URLByAppendingPathComponent:NSUUID.UUID.UUIDString isDirectory:YES];
  NSError *error = nil;
  BOOL copied = [[NSFileManager defaultManager] createDirectoryAtURL:directory withIntermediateDirectories:YES attributes:nil error:&error];
  NSURL *destination = [directory URLByAppendingPathComponent:source.lastPathComponent];
  if (copied) copied = [[NSFileManager defaultManager] copyItemAtURL:source toURL:destination error:&error];
  if (access) [source stopAccessingSecurityScopedResource];
  if (copied) self.resolve(@{@"uri": destination.absoluteString, @"name": source.lastPathComponent});
  else self.reject(@"file_import_failed", error.localizedDescription ?: @"文件导入失败", error);
  self.resolve = nil; self.reject = nil;
}
- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)controller
{
  if (self.resolve) self.resolve(nil);
  self.resolve = nil; self.reject = nil;
}
@end

@interface RNIOSClipboard : NSObject <RCTBridgeModule>
@end
@implementation RNIOSClipboard
RCT_EXPORT_MODULE();
+ (BOOL)requiresMainQueueSetup { return NO; }
RCT_EXPORT_METHOD(setText:(NSString *)text)
{
  dispatch_async(dispatch_get_main_queue(), ^{ UIPasteboard.generalPasteboard.string = text ?: @""; });
}
@end

static NSString *const ClaroraShareAppGroup = @"group.com.clarora.app";
static NSString *const ClaroraPendingShareKey = @"clarora.pendingVideoShares";
static NSString *const ClaroraPendingSharePrefix = @"clarora.pendingVideoShare.";

@interface RNMobileVideoShare : NSObject <RCTBridgeModule>
@end
@implementation RNMobileVideoShare
RCT_EXPORT_MODULE();
+ (BOOL)requiresMainQueueSetup { return NO; }
- (dispatch_queue_t)methodQueue { return dispatch_get_main_queue(); }
RCT_EXPORT_METHOD(pendingShares:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  NSUserDefaults *defaults = [[NSUserDefaults alloc] initWithSuiteName:ClaroraShareAppGroup];
  // New shares use one key per item, so acknowledgement of A cannot overwrite
  // an extension append of B in another process.
  NSMutableArray *entries = [NSMutableArray array];
  for (NSString *key in defaults.dictionaryRepresentation) {
    if (![key hasPrefix:ClaroraPendingSharePrefix]) continue;
    NSDictionary *entry = [defaults dictionaryForKey:key];
    if ([entry isKindOfClass:[NSDictionary class]]) [entries addObject:entry];
  }
  [entries sortUsingComparator:^NSComparisonResult(NSDictionary *left, NSDictionary *right) {
    return [left[@"receivedAt"] compare:right[@"receivedAt"]];
  }];
  if (entries.count > 0) {
    resolve(@[entries.firstObject]);
    return;
  }
  NSArray *legacy = [defaults arrayForKey:ClaroraPendingShareKey];
  NSDictionary *first = [legacy isKindOfClass:[NSArray class]] && legacy.count > 0 ? legacy.firstObject : nil;
  resolve([first isKindOfClass:[NSDictionary class]] ? @[first] : @[]);
}
RCT_EXPORT_METHOD(ackShare:(NSString *)shareId)
{
  if (shareId.length == 0) return;
  NSUserDefaults *defaults = [[NSUserDefaults alloc] initWithSuiteName:ClaroraShareAppGroup];
  [defaults removeObjectForKey:[ClaroraPendingSharePrefix stringByAppendingString:shareId]];
  NSArray *legacy = [defaults arrayForKey:ClaroraPendingShareKey];
  if ([legacy isKindOfClass:[NSArray class]]) {
    NSMutableArray *remaining = [NSMutableArray array];
    for (id entry in legacy) {
      if (![entry isKindOfClass:[NSDictionary class]]) continue;
      if (![((NSDictionary *)entry)[@"id"] isEqualToString:shareId]) [remaining addObject:entry];
    }
    [defaults setObject:remaining forKey:ClaroraPendingShareKey];
  }
  [defaults synchronize];
}
RCT_EXPORT_METHOD(hasClipboardUrl:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  if (@available(iOS 16.0, *)) {
    NSSet *patterns = [NSSet setWithObject:UIPasteboardDetectionPatternProbableWebURL];
    [UIPasteboard.generalPasteboard detectPatternsForPatterns:patterns completionHandler:^(NSSet *found, NSError *error) {
      resolve(@(found.count > 0));
    }];
    return;
  }
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
  resolve(@(UIPasteboard.generalPasteboard.hasURLs));
#pragma clang diagnostic pop
}
RCT_EXPORT_METHOD(getClipboardText:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  resolve(UIPasteboard.generalPasteboard.string ?: @"");
}
RCT_EXPORT_METHOD(getClipboardChangeCount:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  // changeCount is a non-content counter; comparing it lets the app suppress a
  // dismissed URL without reading the clipboard again.
  resolve(@(UIPasteboard.generalPasteboard.changeCount));
}
RCT_EXPORT_METHOD(getClipboardSnapshot:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  UIPasteboard *pasteboard = UIPasteboard.generalPasteboard;
  // Read the version and text in one bridge call. If the pasteboard changes
  // mid-read, retry rather than pairing text with the wrong version.
  for (NSInteger attempt = 0; attempt < 3; attempt++) {
    NSInteger before = pasteboard.changeCount;
    NSString *text = pasteboard.string ?: @"";
    NSInteger after = pasteboard.changeCount;
    if (before == after) {
      resolve(@{@"text": text, @"changeCount": @(after), @"verified": @YES});
      return;
    }
  }
  resolve(@{@"text": @"", @"changeCount": @(pasteboard.changeCount), @"verified": @NO});
}
@end

@interface RNIOSAudio : NSObject <RCTBridgeModule, AVAudioPlayerDelegate>
@property(nonatomic, strong) AVAudioPlayer *player;
@property(nonatomic, strong) AVAudioPlayer *feed0;
@property(nonatomic, strong) AVAudioPlayer *feed1;
@property(nonatomic, strong) AVAudioPlayer *breakPlayer;
@property(nonatomic, strong) AVAudioRecorder *recorder;
@property(nonatomic) BOOL completed;
@end

@implementation RNIOSAudio
RCT_EXPORT_MODULE();
+ (BOOL)requiresMainQueueSetup { return NO; }
- (dispatch_queue_t)methodQueue { return dispatch_get_main_queue(); }
- (instancetype)init
{
  if ((self = [super init])) {
    [[NSNotificationCenter defaultCenter] addObserver:self selector:@selector(interrupted:) name:AVAudioSessionInterruptionNotification object:nil];
  }
  return self;
}
- (void)dealloc { [[NSNotificationCenter defaultCenter] removeObserver:self]; }
- (void)interrupted:(NSNotification *)notification
{
  if ([notification.userInfo[AVAudioSessionInterruptionTypeKey] unsignedIntegerValue] == AVAudioSessionInterruptionTypeBegan) {
    [self.player pause]; [self.feed0 pause]; [self.feed1 pause]; [self.breakPlayer pause];
    [self.recorder stop];
  }
}
- (BOOL)activate:(BOOL)record error:(NSError **)error
{
  AVAudioSession *session = AVAudioSession.sharedInstance;
  return [session setCategory:record ? AVAudioSessionCategoryPlayAndRecord : AVAudioSessionCategoryPlayback
                      mode:AVAudioSessionModeDefault
                   options:record ? AVAudioSessionCategoryOptionDefaultToSpeaker : 0 error:error]
      && [session setActive:YES error:error];
}
- (AVAudioPlayer *)open:(NSString *)path error:(NSError **)error
{
  NSURL *url = [path hasPrefix:@"file://"] ? [NSURL URLWithString:path] : [NSURL fileURLWithPath:path];
  AVAudioPlayer *player = [[AVAudioPlayer alloc] initWithContentsOfURL:url error:error];
  player.enableRate = YES;
  [player prepareToPlay];
  return player;
}
- (NSDictionary *)snapshot:(AVAudioPlayer *)player
{
  if (!player) return @{@"isLoaded": @NO, @"isPlaying": @NO, @"positionMillis": @0};
  return @{@"isLoaded": @YES, @"isPlaying": @(player.isPlaying), @"positionMillis": @(player.currentTime * 1000),
           @"durationMillis": @(player.duration * 1000), @"didJustFinish": @(player == self.player && self.completed)};
}
- (void)audioPlayerDidFinishPlaying:(AVAudioPlayer *)player successfully:(BOOL)flag
{
  if (player == self.player) self.completed = flag;
}
RCT_EXPORT_METHOD(load:(NSString *)path rate:(double)rate resolver:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  [self.player stop]; self.player = nil; self.completed = NO;
  NSError *error = nil;
  self.player = [self open:path error:&error];
  if (!self.player) { reject(@"audio_load", error.localizedDescription, error); return; }
  self.player.delegate = self;
  self.player.rate = rate;
  resolve([self snapshot:self.player]);
}
RCT_EXPORT_METHOD(play:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  NSError *error = nil;
  if (!self.player || ![self activate:NO error:&error] || ![self.player play]) {
    reject(@"audio_play", error.localizedDescription ?: @"无法播放音频", error); return;
  }
  self.completed = NO; resolve([self snapshot:self.player]);
}
RCT_EXPORT_METHOD(pause:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{ [self.player pause]; resolve([self snapshot:self.player]); }
RCT_EXPORT_METHOD(status:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{ resolve([self snapshot:self.player]); }
RCT_EXPORT_METHOD(setPosition:(double)ms resolver:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{ self.player.currentTime = MAX(0, MIN(ms / 1000, self.player.duration)); self.completed = NO; resolve([self snapshot:self.player]); }
RCT_EXPORT_METHOD(setRate:(double)rate resolver:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{ self.player.rate = rate; resolve([self snapshot:self.player]); }
RCT_EXPORT_METHOD(setLoop:(BOOL)loop resolver:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{ self.player.numberOfLoops = loop ? -1 : 0; resolve([self snapshot:self.player]); }
RCT_EXPORT_METHOD(unload:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{ [self.player stop]; self.player = nil; self.completed = NO; resolve(nil); }
- (AVAudioPlayer *)slot:(NSInteger)slot { return slot == 0 ? self.feed0 : self.feed1; }
RCT_EXPORT_METHOD(feedPrepare:(NSInteger)slot path:(NSString *)path startMs:(double)ms resolver:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  if (slot < 0 || slot > 1) { reject(@"feed_slot", @"无效的预加载位置", nil); return; }
  [[self slot:slot] stop];
  NSError *error = nil;
  AVAudioPlayer *player = [self open:path error:&error];
  if (slot == 0) self.feed0 = player; else self.feed1 = player;
  if (!player) { reject(@"feed_load", error.localizedDescription, error); return; }
  player.currentTime = MAX(0, MIN(ms / 1000, player.duration));
  resolve([self snapshot:player]);
}
RCT_EXPORT_METHOD(feedPlay:(NSInteger)slot resolver:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  NSError *error = nil;
  AVAudioPlayer *player = [self slot:slot];
  if (!player || ![self activate:NO error:&error] || ![player play]) { reject(@"feed_play", error.localizedDescription ?: @"片段播放失败", error); return; }
  resolve([self snapshot:player]);
}
RCT_EXPORT_METHOD(feedPause:(NSInteger)slot resolver:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{ AVAudioPlayer *player = [self slot:slot]; [player pause]; resolve([self snapshot:player]); }
RCT_EXPORT_METHOD(feedStatus:(NSInteger)slot resolver:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{ resolve([self snapshot:[self slot:slot]]); }
RCT_EXPORT_METHOD(feedUnload:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{ [self.feed0 stop]; [self.feed1 stop]; self.feed0 = nil; self.feed1 = nil; resolve(nil); }
RCT_EXPORT_METHOD(startRecording:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  [AVAudioSession.sharedInstance requestRecordPermission:^(BOOL granted) {
    dispatch_async(dispatch_get_main_queue(), ^{
      if (!granted) { reject(@"microphone_denied", @"请在系统设置中允许麦克风权限", nil); return; }
      if (self.recorder) { reject(@"recording_busy", @"请先结束当前录音", nil); return; }
      [self.player pause]; [self.feed0 pause]; [self.feed1 pause]; [self.breakPlayer pause];
      NSError *error = nil;
      if (![self activate:YES error:&error]) { reject(@"record_session", error.localizedDescription, error); return; }
      NSURL *url = [NSURL fileURLWithPath:[NSTemporaryDirectory() stringByAppendingPathComponent:[NSUUID.UUID.UUIDString stringByAppendingString:@".m4a"]]];
      self.recorder = [[AVAudioRecorder alloc] initWithURL:url settings:@{AVFormatIDKey: @(kAudioFormatMPEG4AAC), AVSampleRateKey: @44100, AVNumberOfChannelsKey: @1, AVEncoderAudioQualityKey: @(AVAudioQualityHigh)} error:&error];
      if (!self.recorder || ![self.recorder record]) {
        self.recorder = nil;
        [self activate:NO error:nil];
        reject(@"record_start", error.localizedDescription ?: @"录音启动失败", error); return;
      }
      resolve(@YES);
    });
  }];
}
RCT_EXPORT_METHOD(stopRecording:(RCTPromiseResolveBlock)resolve rejecter:(RCTPromiseRejectBlock)reject)
{
  if (!self.recorder) { reject(@"record_missing", @"没有进行中的录音", nil); return; }
  NSURL *url = self.recorder.url;
  [self.recorder stop]; self.recorder = nil;
  [self activate:NO error:nil];
  resolve(@{@"uri": url.absoluteString, @"name": url.lastPathComponent});
}
RCT_EXPORT_METHOD(playChime) { AudioServicesPlaySystemSound(1057); }
RCT_EXPORT_METHOD(playBreak:(NSString *)path)
{
  [self.breakPlayer stop];
  if (![self activate:NO error:nil]) return;
  self.breakPlayer = [self open:path error:nil]; self.breakPlayer.numberOfLoops = -1;
  [self.breakPlayer play];
}
RCT_EXPORT_METHOD(pauseBreak) { [self.breakPlayer pause]; }
RCT_EXPORT_METHOD(resumeBreak) { if ([self activate:NO error:nil]) [self.breakPlayer play]; }
RCT_EXPORT_METHOD(stopBreak) { [self.breakPlayer stop]; self.breakPlayer = nil; }
@end

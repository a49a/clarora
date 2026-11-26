#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

static NSString *const ClaroraShareAppGroup = @"group.com.clarora.app";
static NSString *const ClaroraPendingShareKey = @"clarora.pendingVideoShares";
static NSString *const ClaroraPendingSharePrefix = @"clarora.pendingVideoShare.";

@interface ShareViewController : UIViewController
@property(nonatomic, strong) UILabel *statusLabel;
@end

@implementation ShareViewController

- (void)viewDidLoad
{
  [super viewDidLoad];
  self.view.backgroundColor = [UIColor systemBackgroundColor];

  UILabel *title = [[UILabel alloc] init];
  title.translatesAutoresizingMaskIntoConstraints = NO;
  title.font = [UIFont preferredFontForTextStyle:UIFontTextStyleHeadline];
  title.text = @"保存到 Clarora";
  title.textAlignment = NSTextAlignmentCenter;

  self.statusLabel = [[UILabel alloc] init];
  self.statusLabel.translatesAutoresizingMaskIntoConstraints = NO;
  self.statusLabel.font = [UIFont preferredFontForTextStyle:UIFontTextStyleSubheadline];
  self.statusLabel.textColor = [UIColor secondaryLabelColor];
  self.statusLabel.textAlignment = NSTextAlignmentCenter;
  self.statusLabel.numberOfLines = 0;
  self.statusLabel.text = @"正在读取分享的链接…";

  UIButton *done = [UIButton buttonWithType:UIButtonTypeSystem];
  done.translatesAutoresizingMaskIntoConstraints = NO;
  [done setTitle:@"完成" forState:UIControlStateNormal];
  [done addTarget:self action:@selector(finish) forControlEvents:UIControlEventTouchUpInside];

  [self.view addSubview:title];
  [self.view addSubview:self.statusLabel];
  [self.view addSubview:done];
  [NSLayoutConstraint activateConstraints:@[
    [title.topAnchor constraintEqualToAnchor:self.view.safeAreaLayoutGuide.topAnchor constant:36],
    [title.leadingAnchor constraintEqualToAnchor:self.view.leadingAnchor constant:24],
    [title.trailingAnchor constraintEqualToAnchor:self.view.trailingAnchor constant:-24],
    [self.statusLabel.topAnchor constraintEqualToAnchor:title.bottomAnchor constant:16],
    [self.statusLabel.leadingAnchor constraintEqualToAnchor:self.view.leadingAnchor constant:32],
    [self.statusLabel.trailingAnchor constraintEqualToAnchor:self.view.trailingAnchor constant:-32],
    [done.topAnchor constraintEqualToAnchor:self.statusLabel.bottomAnchor constant:28],
    [done.centerXAnchor constraintEqualToAnchor:self.view.centerXAnchor],
  ]];
  [self inspectInput];
}

- (void)inspectInput
{
  NSMutableArray<NSString *> *texts = [NSMutableArray array];
  NSMutableArray *attachments = [NSMutableArray array];
  for (NSExtensionItem *item in self.extensionContext.inputItems) {
    if (item.attributedContentText.string.length) [texts addObject:item.attributedContentText.string];
    if (item.attributedTitle.string.length) [texts addObject:item.attributedTitle.string];
    for (NSItemProvider *provider in item.attachments) [attachments addObject:provider];
  }

  if (attachments.count == 0) {
    [self store:texts];
    return;
  }

  dispatch_group_t group = dispatch_group_create();
  for (NSItemProvider *provider in attachments) {
    NSString *type = nil;
    if ([provider hasItemConformingToTypeIdentifier:UTTypeURL.identifier]) {
      type = UTTypeURL.identifier;
    } else if ([provider hasItemConformingToTypeIdentifier:UTTypePlainText.identifier]) {
      type = UTTypePlainText.identifier;
    }
    if (!type) continue;
    dispatch_group_enter(group);
    [provider loadItemForTypeIdentifier:type options:nil completionHandler:^(id item, NSError *error) {
      @synchronized (texts) {
        if ([item isKindOfClass:NSURL.class]) [texts addObject:[(NSURL *)item absoluteString]];
        else if ([item isKindOfClass:NSString.class]) [texts addObject:(NSString *)item];
      }
      dispatch_group_leave(group);
    }];
  }
  __weak typeof(self) weakSelf = self;
  dispatch_group_notify(group, dispatch_get_main_queue(), ^{
    [weakSelf store:texts];
  });
}

- (void)store:(NSArray<NSString *> *)texts
{
  NSString *candidate = nil;
  NSString *title = nil;
  NSRegularExpression *regex = [NSRegularExpression regularExpressionWithPattern:@"https?://(?:b23\\.tv|bili2233\\.cn)/[A-Za-z0-9]+(?:\\?[^\\s]*)?|https?://(?:www\\.|m\\.)?bilibili\\.com/video/(?:BV[0-9A-Za-z]{10}|av[1-9][0-9]*)[^\\s]*" options:NSRegularExpressionCaseInsensitive error:nil];
  for (NSString *text in texts) {
    if (!title.length && text.length) title = text;
    NSRange range = [regex rangeOfFirstMatchInString:text options:0 range:NSMakeRange(0, text.length)];
    if (range.location != NSNotFound) {
      candidate = [text substringWithRange:range];
      title = text;
      break;
    }
  }
  if (!candidate.length) candidate = texts.firstObject;
  if (!candidate.length) {
    self.statusLabel.text = @"没有读取到可导入的链接，请从 B 站「分享 → 更多」重试。";
    return;
  }

  NSUserDefaults *defaults = [[NSUserDefaults alloc] initWithSuiteName:ClaroraShareAppGroup];
  // One defaults key per share makes the extension's append independent of the
  // main app's per-ID acknowledgement. A shared array would lose B when an ack
  // and an append race across the two processes.
  NSString *identifier = NSUUID.UUID.UUIDString;
  NSString *shareKey = [ClaroraPendingSharePrefix stringByAppendingString:identifier];
  NSDictionary *share = @{
    @"id": identifier,
    @"url": candidate,
    @"title": title ?: candidate,
    @"receivedAt": @([[NSDate date] timeIntervalSince1970]),
  };
  [defaults setObject:share forKey:shareKey];
  NSMutableArray<NSString *> *keys = [NSMutableArray array];
  for (NSString *key in defaults.dictionaryRepresentation) {
    if ([key hasPrefix:ClaroraPendingSharePrefix]) [keys addObject:key];
  }
  [keys sortUsingComparator:^NSComparisonResult(NSString *left, NSString *right) {
    NSDictionary *a = [defaults dictionaryForKey:left];
    NSDictionary *b = [defaults dictionaryForKey:right];
    return [a[@"receivedAt"] compare:b[@"receivedAt"]];
  }];
  while (keys.count > 20) {
    [defaults removeObjectForKey:keys.firstObject];
    [keys removeObjectAtIndex:0];
  }
  [defaults synchronize];
  self.statusLabel.text = @"已保存，打开 Clarora 后会自动弹出导入确认。";
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.2 * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    [self finish];
  });
}

- (void)finish
{
  [self.extensionContext completeRequestReturningItems:@[] completionHandler:nil];
}
@end

#import <Carbon/Carbon.h>
#import <Foundation/Foundation.h>

// Read both built-in translation tables without changing the user's input
// source.
static BOOL translate(NSString *identifier, const UInt16 keys[5]) {
  NSArray *sources = CFBridgingRelease(TISCreateInputSourceList(NULL, true));
  NSData *data = nil;
  for (id item in sources) {
    TISInputSourceRef source = (__bridge TISInputSourceRef)item;
    NSString *name = (__bridge NSString *)TISGetInputSourceProperty(
        source, kTISPropertyInputSourceID);
    if ([name isEqualToString:identifier]) {
      data = (__bridge NSData *)TISGetInputSourceProperty(
          source, kTISPropertyUnicodeKeyLayoutData);
      break;
    }
  }
  if (!data.length) {
    return NO;
  }
  UInt32 state = 0;
  NSMutableString *result = [NSMutableString string];
  for (unsigned index = 0; index < 5; index++) {
    UniChar buffer[16];
    UniCharCount length = 0;
    UInt32 modifiers = index >= 3 ? (optionKey >> 8) : 0;
    OSStatus status =
        UCKeyTranslate(data.bytes, keys[index], kUCKeyActionDown, modifiers,
                       kKeyboardISO, 0, &state, 16, &length, buffer);
    if (status != noErr) {
      return NO;
    }
    if (index == 0) {
      if (!state || length != 0) {
        return NO;
      }
    } else if (!length) {
      return NO;
    }
    [result appendString:[NSString stringWithCharacters:buffer length:length]];
  }
  puts(result.UTF8String);
  return YES;
}

int main(void) {
  @autoreleasepool {
    const UInt16 iso[] = {kVK_ANSI_Quote, kVK_ANSI_E, kVK_ANSI_Semicolon,
                          kVK_ANSI_2, kVK_ANSI_E};
    const UInt16 spanish[] = {kVK_ANSI_LeftBracket, kVK_ANSI_E,
                              kVK_ANSI_Semicolon, kVK_ANSI_G, kVK_ANSI_U};
    return translate(@"com.apple.keylayout.Spanish-ISO", iso) &&
                   translate(@"com.apple.keylayout.Spanish", spanish)
               ? 0
               : 1;
  }
}

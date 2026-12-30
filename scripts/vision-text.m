// Off-screen test cards and OCR of the JPEG received from the SayHand simulator.
// This helper never requests a display, camera, keyboard or microphone.
#import <AppKit/AppKit.h>
#import <Vision/Vision.h>
#import <math.h>

static int render(char **words) {
    NSInteger width = 1200, height = 720;
    NSBitmapImageRep *canvas = [[NSBitmapImageRep alloc]
        initWithBitmapDataPlanes:NULL pixelsWide:width pixelsHigh:height bitsPerSample:8
        samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace
        bytesPerRow:0 bitsPerPixel:0];
    if (!canvas) return 3;
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithBitmapImageRep:canvas];
    [[NSColor colorWithDeviceWhite:0.95 alpha:1] setFill];
    NSRectFill(NSMakeRect(0, 0, width, height));
    NSDictionary *style = @{
        NSFontAttributeName: [NSFont systemFontOfSize:52 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: [NSColor colorWithDeviceRed:0.06 green:0.16 blue:0.31 alpha:1]
    };
    NSMutableArray *bounds = [NSMutableArray new];
    for (int i = 0; i < 9; i++) {
        NSString *label = [NSString stringWithUTF8String:words[i]];
        int left = (i % 3) * 400 + 30, top = (i / 3) * 240 + 27;
        NSRect card = NSMakeRect(left, height - top - 186, 340, 186);
        NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:card xRadius:18 yRadius:18];
        [NSColor.whiteColor setFill];
        [path fill];
        [[NSColor colorWithDeviceWhite:0.77 alpha:1] setStroke];
        path.lineWidth = 2;
        [path stroke];
        NSSize size = [label sizeWithAttributes:style];
        NSPoint at = NSMakePoint(round(NSMidX(card) - size.width / 2), round(NSMidY(card) - size.height / 2));
        [label drawAtPoint:at withAttributes:style];
        [bounds addObject:@[@(left), @(top), @(left + 340), @(top + 186)]];
    }
    [NSGraphicsContext restoreGraphicsState];
    NSData *png = [canvas representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    if (!png.length) return 3;
    [[NSFileHandle fileHandleWithStandardOutput] writeData:png];
    [[NSFileHandle fileHandleWithStandardError] writeData:[NSJSONSerialization dataWithJSONObject:bounds options:0 error:NULL]];
    return 0;
}

static int recognize(void) {
    NSData *bytes = [NSFileHandle.fileHandleWithStandardInput readDataToEndOfFile];
    if (bytes.length > 10000000) return 4;
    NSBitmapImageRep *image = [NSBitmapImageRep imageRepWithData:bytes];
    if (!image || !image.CGImage) return 4;
    VNRecognizeTextRequest *request = [VNRecognizeTextRequest new];
    request.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
    request.recognitionLanguages = @[@"zh-Hans", @"en-US"];
    request.usesLanguageCorrection = NO;
    request.minimumTextHeight = 0.02;
    VNImageRequestHandler *reader = [[VNImageRequestHandler alloc] initWithCGImage:image.CGImage options:@{}];
    NSError *error = nil;
    if (![reader performRequests:@[request] error:&error]) {
        fprintf(stderr, "Vision failed (%ld)\n", (long)error.code);
        return 5;
    }
    NSMutableArray *labels = [NSMutableArray new];
    for (VNRecognizedTextObservation *item in request.results) {
        VNRecognizedText *best = [item topCandidates:1].firstObject;
        if (!best) continue;
        CGRect box = item.boundingBox;
        [labels addObject:@{
            @"text":best.string,
            @"x":@(lround(CGRectGetMidX(box) * image.pixelsWide)),
            @"y":@(lround((1-CGRectGetMidY(box)) * image.pixelsHigh)),
            @"confidence":@(best.confidence)
        }];
    }
    NSDictionary *payload = @{@"width":@(image.pixelsWide), @"height":@(image.pixelsHigh), @"labels":labels};
    [[NSFileHandle fileHandleWithStandardOutput] writeData:[NSJSONSerialization dataWithJSONObject:payload options:0 error:NULL]];
    return 0;
}

int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc == 11 && !strcmp(argv[1], "render")) return render(&argv[2]);
        if (argc == 2 && !strcmp(argv[1], "scan")) return recognize();
        return 2;
    }
}

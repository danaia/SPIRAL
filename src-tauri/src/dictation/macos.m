#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>
#include <errno.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static AVAudioEngine *engine;

static _Noreturn void fail(NSString *message) {
    fprintf(stderr, "%s\n", message.UTF8String);
    exit(EXIT_FAILURE);
}

static void write_samples(const int16_t *samples, size_t count) {
    const char *bytes = (const char *)samples;
    size_t remaining = count * sizeof(*samples);
    while (remaining > 0) {
        ssize_t written = write(STDOUT_FILENO, bytes, remaining);
        if (written < 0 && errno == EINTR) {
            continue;
        }
        if (written <= 0) {
            exit(EXIT_FAILURE);
        }
        bytes += written;
        remaining -= written;
    }
}

static void start_recording(uint32_t sample_rate) {
    engine = [[AVAudioEngine alloc] init];
    AVAudioInputNode *input = engine.inputNode;
    AVAudioFormat *source = [input outputFormatForBus:0];
    if (source.channelCount == 0 || source.sampleRate <= 0) {
        fail(@"No microphone is available. Check the default input in Sound settings.");
    }

    AVAudioFormat *destination = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatInt16
        sampleRate:sample_rate channels:1 interleaved:YES];
    AVAudioConverter *converter = [[AVAudioConverter alloc] initFromFormat:source toFormat:destination];
    if (!converter) {
        fail(@"Could not convert microphone audio to the format SPIRAL needs.");
    }

    [input installTapOnBus:0 bufferSize:1024 format:source
        block:^(AVAudioPCMBuffer *buffer, AVAudioTime *when) {
            (void)when;
            if (buffer.frameLength == 0) {
                return;
            }
            @autoreleasepool {
                AVAudioFrameCount capacity = (AVAudioFrameCount)ceil(
                    buffer.frameLength * destination.sampleRate / source.sampleRate) + 32;
                AVAudioPCMBuffer *output = [[AVAudioPCMBuffer alloc]
                    initWithPCMFormat:destination frameCapacity:capacity];
                __block BOOL suppliedInput = NO;
                NSError *error = nil;
                AVAudioConverterOutputStatus status = [converter convertToBuffer:output
                    error:&error withInputFromBlock:^AVAudioBuffer *(AVAudioPacketCount packets,
                        AVAudioConverterInputStatus *inputStatus) {
                            (void)packets;
                            if (suppliedInput) {
                                *inputStatus = AVAudioConverterInputStatus_NoDataNow;
                                return nil;
                            }
                            suppliedInput = YES;
                            *inputStatus = AVAudioConverterInputStatus_HaveData;
                            return buffer;
                        }];
                if (status == AVAudioConverterOutputStatus_Error) {
                    fail(error.localizedDescription ?: @"Could not convert microphone audio.");
                }
                if (output.frameLength > 0) {
                    write_samples(output.int16ChannelData[0], output.frameLength);
                }
            }
        }];

    NSError *error = nil;
    if (![engine startAndReturnError:&error]) {
        fail(error.localizedDescription ?: @"Could not start the microphone.");
    }
}

_Noreturn void spiral_record_microphone(uint32_t sample_rate) {
    NSString *permission_error =
        @"Allow SPIRAL to use the microphone in System Settings → Privacy & Security → Microphone.";
    switch ([AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio]) {
        case AVAuthorizationStatusAuthorized:
            dispatch_async(dispatch_get_main_queue(), ^{ start_recording(sample_rate); });
            break;
        case AVAuthorizationStatusNotDetermined: {
            [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) {
                if (!granted) {
                    fail(permission_error);
                }
                dispatch_async(dispatch_get_main_queue(), ^{ start_recording(sample_rate); });
            }];
            break;
        }
        default:
            fail(permission_error);
    }
    dispatch_main();
}

// vision_matte — BETA. Makes a black-and-white matte video of the people (or the main subject) in a
// video with Apple Vision, on this Mac (Neural Engine). White = keep, black = cut away.
// Used by Adzim's studio tool `cutout_matte`; PremiereAI then lays it over the clip with Track Matte Key.
//
//   vision_matte <in.mov> <out.mp4> [--mode person|subject] [--quality fast|balanced|accurate]
//                [--start SEC] [--end SEC] [--smooth 0..0.9]
// Prints progress lines `progress <done> <total>` and finally `done <out> <frames> <fps>` on stdout.
import AVFoundation
import CoreImage
import Foundation
import Vision

func fail(_ s: String) -> Never { FileHandle.standardError.write((s + "\n").data(using: .utf8)!); exit(1) }

var args = Array(CommandLine.arguments.dropFirst())
guard args.count >= 2 else { fail("usage: vision_matte <in> <out.mp4> [--mode person|subject] [--quality fast|balanced|accurate] [--start s] [--end s] [--smooth k]") }
let inURL = URL(fileURLWithPath: args.removeFirst())
let outURL = URL(fileURLWithPath: args.removeFirst())
var mode = "person", quality = "accurate", start = 0.0, end = Double.infinity, smooth = 0.1
while !args.isEmpty {
    let k = args.removeFirst()
    guard !args.isEmpty else { fail("missing value for \(k)") }
    let v = args.removeFirst()
    switch k {
    case "--mode": mode = v
    case "--quality": quality = v
    case "--start": start = Double(v) ?? 0
    case "--end": end = Double(v) ?? .infinity
    case "--smooth": smooth = min(max(Double(v) ?? 0.1, 0), 0.9)
    default: fail("unknown option \(k)")
    }
}
guard ["person", "subject"].contains(mode) else { fail("mode must be person or subject") }

let asset = AVURLAsset(url: inURL)
let sem = DispatchSemaphore(value: 0)
var vtrack: AVAssetTrack?
var duration = CMTime.zero
Task {
    vtrack = try? await asset.loadTracks(withMediaType: .video).first
    duration = (try? await asset.load(.duration)) ?? .zero
    sem.signal()
}
sem.wait()
guard let track = vtrack else { fail("no video track in \(inURL.path)") }
var size = CGSize.zero, transform = CGAffineTransform.identity, fps: Float = 30
Task {
    size = (try? await track.load(.naturalSize)) ?? .zero
    transform = (try? await track.load(.preferredTransform)) ?? .identity
    fps = (try? await track.load(.nominalFrameRate)) ?? 30
    sem.signal()
}
sem.wait()
let W = Int(size.width), H = Int(size.height)
guard W > 0, H > 0 else { fail("can't read the video's size") }

let reader: AVAssetReader
do { reader = try AVAssetReader(asset: asset) } catch { fail("can't read the video: \(error.localizedDescription)") }
let total = duration.seconds
let from = max(0, start), to = min(end, total)
guard to > from else { fail("empty range") }
reader.timeRange = CMTimeRange(start: CMTime(seconds: from, preferredTimescale: 600), end: CMTime(seconds: to, preferredTimescale: 600))
let output = AVAssetReaderTrackOutput(track: track, outputSettings: [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA])
output.alwaysCopiesSampleData = false
reader.add(output)

try? FileManager.default.removeItem(at: outURL)
let writer: AVAssetWriter
do { writer = try AVAssetWriter(outputURL: outURL, fileType: .mp4) } catch { fail("can't write \(outURL.path): \(error.localizedDescription)") }
let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
    AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: W, AVVideoHeightKey: H,
    AVVideoCompressionPropertiesKey: [AVVideoAverageBitRateKey: max(4_000_000, W * H * 4), AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel],
])
input.transform = transform
input.expectsMediaDataInRealTime = false
let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA, kCVPixelBufferWidthKey as String: W, kCVPixelBufferHeightKey as String: H,
])
writer.add(input)
guard reader.startReading() else { fail("can't decode: \(reader.error?.localizedDescription ?? "?")") }
writer.startWriting()
writer.startSession(atSourceTime: .zero)  // the matte starts at 0: frame 0 is the source at `from`

let ci = CIContext(options: [.useSoftwareRenderer: false])
let personReq = VNGeneratePersonSegmentationRequest()
personReq.qualityLevel = quality == "fast" ? .fast : quality == "accurate" ? .accurate : .balanced
personReq.outputPixelFormat = kCVPixelFormatType_OneComponent8
let seq = VNSequenceRequestHandler()
var previous: CIImage?
var frames = 0
let expected = max(1, Int((to - from) * Double(fps)))
let full = CGRect(x: 0, y: 0, width: W, height: H)

func matte(for pb: CVPixelBuffer) -> CIImage {
    var mask: CVPixelBuffer?
    if mode == "person" {
        try? seq.perform([personReq], on: pb)
        mask = personReq.results?.first?.pixelBuffer
    } else {
        let req = VNGenerateForegroundInstanceMaskRequest()
        let handler = VNImageRequestHandler(cvPixelBuffer: pb)
        if (try? handler.perform([req])) != nil, let obs = req.results?.first {
            mask = try? obs.generateScaledMaskForImage(forInstances: obs.allInstances, from: handler)
        }
    }
    guard let m = mask else { return CIImage(color: .black).cropped(to: full) }
    var img = CIImage(cvPixelBuffer: m)
    img = img.transformed(by: CGAffineTransform(scaleX: CGFloat(W) / img.extent.width, y: CGFloat(H) / img.extent.height))
    // the mask is one channel: make it grey
    img = img.applyingFilter("CIColorMatrix", parameters: [
        "inputRVector": CIVector(x: 1, y: 0, z: 0, w: 0), "inputGVector": CIVector(x: 1, y: 0, z: 0, w: 0),
        "inputBVector": CIVector(x: 1, y: 0, z: 0, w: 0), "inputAVector": CIVector(x: 0, y: 0, z: 0, w: 1),
    ])
    // less flicker: a little of the previous frame's matte
    if smooth > 0, let p = previous {
        img = img.applyingFilter("CIDissolveTransition", parameters: ["inputTargetImage": p, "inputTime": smooth])
    }
    img = img.cropped(to: full)
    previous = img
    return img
}

while let sample = output.copyNextSampleBuffer() {
    autoreleasepool {
        guard let pb = CMSampleBufferGetImageBuffer(sample) else { return }
        let t = CMSampleBufferGetPresentationTimeStamp(sample)
        let img = matte(for: pb)
        while !input.isReadyForMoreMediaData { usleep(2000) }
        guard let pool = adaptor.pixelBufferPool else { return }
        var outPB: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, pool, &outPB)
        guard let o = outPB else { return }
        ci.render(img, to: o)
        adaptor.append(o, withPresentationTime: CMTimeSubtract(t, CMTime(seconds: from, preferredTimescale: t.timescale)))
        frames += 1
        if frames % 10 == 0 { print("progress \(frames) \(expected)"); fflush(stdout) }
    }
}
if reader.status == .failed { fail("decoding stopped: \(reader.error?.localizedDescription ?? "?")") }
input.markAsFinished()
writer.finishWriting { sem.signal() }
sem.wait()
if writer.status != .completed { fail("writing failed: \(writer.error?.localizedDescription ?? "?")") }
print("done \(outURL.path) \(frames) \(fps)")

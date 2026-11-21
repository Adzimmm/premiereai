// Cut the subject out of a picture with macOS Vision (on this Mac, nothing uploaded): a PNG with a transparent
// background. Used by Adzim's studio (studio_mcp.py, `assets` with cutout).
//   swiftc -O adzim/cutout.swift -o cutout && ./cutout in.png out.png
import AppKit
import CoreImage
import Vision

let args = CommandLine.arguments
guard args.count == 3, let src = CIImage(contentsOf: URL(fileURLWithPath: args[1])) else {
    FileHandle.standardError.write("usage: cutout <in> <out.png>\n".data(using: .utf8)!); exit(2)
}
let request = VNGenerateForegroundInstanceMaskRequest()
let handler = VNImageRequestHandler(ciImage: src)
do {
    try handler.perform([request])
    guard let result = request.results?.first else {
        FileHandle.standardError.write("no subject found\n".data(using: .utf8)!); exit(3)
    }
    let buffer = try result.generateMaskedImage(ofInstances: result.allInstances, from: handler, croppedToInstancesExtent: true)
    let out = CIImage(cvPixelBuffer: buffer)
    let ctx = CIContext()
    try ctx.writePNGRepresentation(of: out, to: URL(fileURLWithPath: args[2]), format: .RGBA8,
                                   colorSpace: CGColorSpace(name: CGColorSpace.sRGB)!)
} catch {
    FileHandle.standardError.write("\(error)\n".data(using: .utf8)!); exit(1)
}

// Asks macOS for the thumbnail of a document, the way Finder does, and fails
// unless it is the drawing. Usage: swift check.swift FILE.ligma OUT.png
import AppKit
import QuickLookThumbnailing

let file = URL(fileURLWithPath: CommandLine.arguments[1])
let out = URL(fileURLWithPath: CommandLine.arguments[2])
let request = QLThumbnailGenerator.Request(
    fileAt: file, size: CGSize(width: 256, height: 256), scale: 1, representationTypes: .thumbnail)

func attempt() -> String {
    let done = DispatchSemaphore(value: 0)
    var result = ""
    QLThumbnailGenerator.shared.generateBestRepresentation(for: request) { thumbnail, error in
        defer { done.signal() }
        guard let thumbnail else {
            result = "\(error.map(String.init(describing:)) ?? "nothing")"
            return
        }
        let bitmap = NSBitmapImageRep(cgImage: thumbnail.cgImage)
        try? bitmap.representation(using: .png, properties: [:])?.write(to: out)
        print("ok: a thumbnail of \(bitmap.pixelsWide) by \(bitmap.pixelsHigh)")
    }
    return done.wait(timeout: .now() + 20) == .success ? result : "no answer"
}

// The system can take a moment to find an extension that just arrived.
for _ in 1...5 {
    let problem = attempt()
    if problem.isEmpty { exit(0) }
    print(problem)
    Thread.sleep(forTimeInterval: 2)
}
exit(1)

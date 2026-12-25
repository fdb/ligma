import QuickLookUI
import UniformTypeIdentifiers

/// Shows the drawing when the space bar is pressed on a document in Finder.
@objc(PreviewProvider)
final class PreviewProvider: QLPreviewProvider, QLPreviewingController {
    func providePreview(for request: QLFilePreviewRequest) async throws -> QLPreviewReply {
        let (data, image) = try drawing(in: request.fileURL)
        let type: UTType = data.starts(with: [0xFF, 0xD8]) ? .jpeg : .png
        let size = CGSize(width: image.pixelsWide, height: image.pixelsHigh)
        return QLPreviewReply(dataOfContentType: type, contentSize: size) { _ in data }
    }
}

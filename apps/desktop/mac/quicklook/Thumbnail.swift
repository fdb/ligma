import AppKit
import QuickLookThumbnailing

/// Shows the drawing itself as the icon of a document in Finder.
@objc(ThumbnailProvider)
final class ThumbnailProvider: QLThumbnailProvider {
    override func provideThumbnail(
        for request: QLFileThumbnailRequest, _ handler: @escaping (QLThumbnailReply?, Error?) -> Void
    ) {
        do {
            let image = try drawing(in: request.fileURL).image
            let (w, h) = (CGFloat(image.pixelsWide), CGFloat(image.pixelsHigh))
            let scale = min(request.maximumSize.width / w, request.maximumSize.height / h)
            let size = CGSize(width: max(1, w * scale), height: max(1, h * scale))
            handler(QLThumbnailReply(contextSize: size, currentContextDrawing: {
                NSGraphicsContext.current?.imageInterpolation = .high
                return image.draw(in: CGRect(origin: .zero, size: size))
            }), nil)
        } catch {
            handler(nil, error) // Finder shows the document icon
        }
    }
}

import AppKit

/// The picture that Ligma puts at the end of every document it saves. Reading
/// only the end keeps this fast for documents of any size.
func drawing(in file: URL) throws -> (data: Data, image: NSBitmapImageRep) {
    let handle = try FileHandle(forReadingFrom: file)
    defer { try? handle.close() }
    let size = try handle.seekToEnd()
    try handle.seek(toOffset: size - min(size, 8 << 20))
    let end = try handle.readToEnd() ?? Data()
    // Quotes in the document's own text are escaped, so this is always the key.
    let key = Data(#""preview":""#.utf8)
    guard let start = end.range(of: key, options: .backwards)?.upperBound,
        let stop = end[start...].firstIndex(of: UInt8(ascii: "\"")),
        let data = Data(base64Encoded: end[start..<stop]),
        let image = NSBitmapImageRep(data: data)
    else {
        throw CocoaError(.fileReadCorruptFile)
    }
    return (data, image)
}

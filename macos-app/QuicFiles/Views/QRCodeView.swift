import AppKit
import CoreImage
import CoreImage.CIFilterBuiltins
import SwiftUI

/// The link as a QR code, for opening it on a phone.
struct QRCodeView: View {
    let text: String
    var size: CGFloat = 200

    var body: some View {
        if let image = Self.image(for: text) {
            Image(nsImage: image)
                .interpolation(.none)
                .resizable()
                .frame(width: size, height: size)
                .accessibilityLabel("QR code of the link")
        } else {
            Text("Could not draw a QR code for this link.")
                .foregroundStyle(.secondary)
        }
    }

    static func image(for text: String) -> NSImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage?.transformed(by: CGAffineTransform(scaleX: 8, y: 8)),
              let cg = CIContext().createCGImage(output, from: output.extent)
        else {
            return nil
        }
        return NSImage(cgImage: cg, size: NSSize(width: output.extent.width, height: output.extent.height))
    }
}

import Foundation

/// A download under way, as the latest progress event told it.
struct Transfer: Equatable {
    var sent: UInt64
    var len: UInt64
    var bytesPerSec: UInt64

    var fraction: Double { len == 0 ? 1 : Double(sent) / Double(len) }
}

extension UInt32 {
    func saturatingDecrement() -> UInt32 { self == 0 ? 0 : self - 1 }
}

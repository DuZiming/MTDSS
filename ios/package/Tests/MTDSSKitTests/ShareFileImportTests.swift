/// ShareFileImportTests — 分享 URL 手递面数据导入(R2#3):
/// - 装载类型定序:具体媒体/文件类先行 → url 手递类次之 → 文本垫底
///   (各档内保 provider 注册序;旧比较器非严格弱序序不定的钉面);
/// - 引用文件落位:字节保真(拷出件逐字节等源)+ 返回实尺寸;
/// - 壳拒发:缺源/目录引用/零字节引用一律拒,零字节拒后 dest 不留残件。
import XCTest
@testable import MTDSSKit

final class ShareFileImportTests: XCTestCase {

    // MARK: 脚手架(每个用例独立临时根)

    private let fm = FileManager.default

    private func makeRoot() throws -> URL {
        let dir = fm.temporaryDirectory
            .appendingPathComponent("mtdss-r2p3-\(UUID().uuidString)")
        try fm.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    /// 确定性伪随机字节流(n 字节;逐字节可复现,保真比对用)。
    private func pseudoRandomBytes(_ n: Int) -> Data {
        var data = Data(capacity: n)
        var x: UInt64 = 0x9E3779B97F4A7C15
        for _ in 0..<n {
            x = x &* 6364136223846793005 &+ 1442695040888963407
            data.append(UInt8(truncatingIfNeeded: x >> 24))
        }
        return data
    }

    // MARK: 装载类型定序

    func testOrderedIdentifiers三档定序() {
        // 具体媒体/文件 → url 手递 → 文本;旧面比较器(只看 lhs 非 text
        // 恒真)序不定,url 类可排首 = 发壳根因之一
        let ordered = ShareFileImport.orderedIdentifiers([
            "public.file-url", "com.apple.quicktime-movie",
            "public.url", "public.plain-text", "public.mpeg-4",
        ])
        XCTAssertEqual(
            ordered,
            ["com.apple.quicktime-movie", "public.mpeg-4", "public.file-url", "public.url", "public.plain-text"])
    }

    func testOrderedIdentifiers档内保Provider序() {
        // filter 拼接 = 稳定:档内相对次序即 provider 注册序
        let ordered = ShareFileImport.orderedIdentifiers([
            "public.url", "public.jpeg", "public.file-url", "public.heic",
        ])
        XCTAssertEqual(ordered, ["public.jpeg", "public.heic", "public.url", "public.file-url"])
    }

    func testOrderedIdentifiers未知类型归具体档() {
        // 未知类型串(UTType 解析 nil)按具体文件类先行(可能出文件表示
        // ——旧面同档,行为不回退)
        let ordered = ShareFileImport.orderedIdentifiers([
            "public.url", "com.vendor.unknown-type",
        ])
        XCTAssertEqual(ordered, ["com.vendor.unknown-type", "public.url"])
    }

    func testIsURLIdentifier判定面() {
        XCTAssertTrue(ShareFileImport.isURLIdentifier("public.file-url"))
        XCTAssertTrue(ShareFileImport.isURLIdentifier("public.url"))
        XCTAssertFalse(ShareFileImport.isURLIdentifier("com.apple.quicktime-movie"))
        XCTAssertFalse(ShareFileImport.isURLIdentifier("public.mpeg-4"))
        XCTAssertFalse(ShareFileImport.isURLIdentifier("public.jpeg"))
        XCTAssertFalse(ShareFileImport.isURLIdentifier("com.vendor.unknown-type"))
    }

    // MARK: 引用文件字节落位

    func testCopyReferencedFile字节保真() throws {
        let root = try makeRoot()
        let source = root.appendingPathComponent("IMG_0001.MOV")
        let payload = pseudoRandomBytes(256 * 1024)
        try payload.write(to: source)
        let dest = root.appendingPathComponent("staged-IMG_0001.MOV")

        let size = try ShareFileImport.copyReferencedFile(from: source, to: dest)

        XCTAssertEqual(size, Int64(payload.count))
        let landed = try Data(contentsOf: dest)
        XCTAssertEqual(landed, payload) // 逐字节等源(壳/截断皆不容)
    }

    func testCopyReferencedFile缺源拒() throws {
        let root = try makeRoot()
        let dest = root.appendingPathComponent("staged-x.MOV")
        XCTAssertThrowsError(
            try ShareFileImport.copyReferencedFile(
                from: root.appendingPathComponent("IMG_MISSING.MOV"), to: dest)
        ) { error in
            guard case ShareQueueError.staleReference = error else {
                return XCTFail("期望 staleReference,实得 \(error)")
            }
        }
        XCTAssertFalse(fm.fileExists(atPath: dest.path)) // 不留残件
    }

    func testCopyReferencedFile目录引用拒() throws {
        let root = try makeRoot()
        let dir = root.appendingPathComponent("AppBundle.dir", isDirectory: true)
        try fm.createDirectory(at: dir, withIntermediateDirectories: true)
        let dest = root.appendingPathComponent("staged-x")
        XCTAssertThrowsError(
            try ShareFileImport.copyReferencedFile(from: dir, to: dest)
        ) { error in
            guard case ShareQueueError.staleReference = error else {
                return XCTFail("期望 staleReference,实得 \(error)")
            }
        }
        XCTAssertFalse(fm.fileExists(atPath: dest.path))
    }

    func testCopyReferencedFile零字节拒且不留壳() throws {
        // 空引用(引用已失效/空表示形)= 壳,拒发——dest 不留零字节残件
        let root = try makeRoot()
        let source = root.appendingPathComponent("VID_EMPTY.MOV")
        try Data().write(to: source)
        let dest = root.appendingPathComponent("staged-VID_EMPTY.MOV")
        XCTAssertThrowsError(
            try ShareFileImport.copyReferencedFile(from: source, to: dest)
        ) { error in
            guard case ShareQueueError.staleReference = error else {
                return XCTFail("期望 staleReference,实得 \(error)")
            }
        }
        XCTAssertFalse(fm.fileExists(atPath: dest.path))
    }
}

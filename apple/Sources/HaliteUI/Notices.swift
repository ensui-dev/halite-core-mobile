import Foundation

/// The open-source notices an app ships: every `licences-*.json` (format 1), written at build
/// time by the core's tools. `licences-icons.json` comes with HaliteUI, `licences-rust.json` with
/// the core release; the app bundles them. Each kind is a section, in the design's order
/// ("Icons", "Rust libraries", "Android libraries", "Swift packages").
public struct Notices: Sendable {
    public let sections: [NoticeSection]
    public let texts: [String: String]

    /// The texts of one group, in order.
    public func texts(of group: NoticeGroup) -> [String] { group.texts.compactMap { texts[$0] } }

    /// Section titles by kind, in display order (vault.md, Settings → About).
    public static let kinds: [(kind: String, title: String)] = [
        ("icons", "Icons"), ("rust", "Rust libraries"), ("android", "Android libraries"), ("swift", "Swift packages"),
    ]

    /// Reads HaliteUI's own notices and every `licences-*.json` in [bundle] (the app's).
    public static func load(from bundle: Bundle = .main) throws -> Notices {
        var urls = [URL]()
        for b in [Bundle.module, bundle] {
            urls += (b.urls(forResourcesWithExtension: "json", subdirectory: nil) ?? [])
                .filter { $0.lastPathComponent.hasPrefix("licences-") }
        }
        // One file per name: an app that also bundles licences-icons.json doesn't show it twice.
        var seen = Set<String>()
        let unique = urls.sorted { $0.lastPathComponent < $1.lastPathComponent }.filter { seen.insert($0.lastPathComponent).inserted }
        return try parse(unique.map { try Data(contentsOf: $0) })
    }

    /// The decoding failed, or a file isn't format 1: the build wrote it, so a mismatch is a bug
    /// to see, not notices to drop quietly.
    public struct FormatError: Error, CustomStringConvertible {
        public let description: String
    }

    /// Merges notices files. Text ids are hashes of the text, the same in every file, so a text
    /// two files share is kept once.
    public static func parse(_ files: [Data]) throws -> Notices {
        var texts = [String: String]()
        var byKind = [String: [NoticeGroup]]()
        var order = [String]()
        for data in files {
            let file: File
            do {
                file = try JSONDecoder().decode(File.self, from: data)
            } catch {
                throw FormatError(description: "a notices file can't be read: \(error)")
            }
            guard file.format == 1 else { throw FormatError(description: "a notices file has format \(file.format), not 1") }
            texts.merge(file.texts ?? [:]) { a, _ in a }
            if byKind[file.kind] == nil { order.append(file.kind) }
            byKind[file.kind, default: []] += file.groups
        }
        let known = kinds.map(\.kind)
        let sections = (known.filter { byKind[$0] != nil } + order.filter { !known.contains($0) }).map { kind in
            NoticeSection(
                kind: kind,
                title: kinds.first { $0.kind == kind }?.title ?? kind,
                groups: byKind[kind, default: []].sorted { $0.name.lowercased() < $1.name.lowercased() }
            )
        }
        return Notices(sections: sections, texts: texts)
    }

    private struct File: Decodable {
        let format: Int
        let kind: String
        let groups: [NoticeGroup]
        let texts: [String: String]?
    }
}

public struct NoticeSection: Sendable, Identifiable {
    public let kind: String
    public let title: String
    public let groups: [NoticeGroup]
    public var id: String { kind }
}

/// One project (crates or libraries that come from the same source), as one row.
public struct NoticeGroup: Decodable, Sendable, Hashable, Identifiable {
    public let name: String
    public let licence: String
    public let url: String?
    public let packages: [NoticePackage]
    public let texts: [String]
    public let notes: [String]
    public var id: String { name }

    enum CodingKeys: String, CodingKey { case name, licence, url, packages, texts, notes }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        name = try c.decode(String.self, forKey: .name)
        licence = try c.decode(String.self, forKey: .licence)
        url = try c.decodeIfPresent(String.self, forKey: .url)
        packages = try c.decodeIfPresent([NoticePackage].self, forKey: .packages) ?? []
        texts = try c.decodeIfPresent([String].self, forKey: .texts) ?? []
        notes = try c.decodeIfPresent([String].self, forKey: .notes) ?? []
    }
}

public struct NoticePackage: Decodable, Sendable, Hashable {
    public let name: String
    public let version: String
    public let licence: String
    public let source: String?
}

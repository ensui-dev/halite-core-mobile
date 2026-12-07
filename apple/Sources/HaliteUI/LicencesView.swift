import SwiftUI

/// Settings → About → Licences (vault.md): a plain list grouped by kind, each row
/// "name · licence". Content only: the app puts it in its navigation stack, with
/// `navigationDestination(for: NoticeGroup.self) { LicenceTextView(group: $0, notices: notices) }`.
public struct LicencesList: View {
    let notices: Notices

    public init(notices: Notices) { self.notices = notices }

    public var body: some View {
        List {
            if notices.sections.isEmpty {
                Text("No open-source notices in this build.")
            }
            ForEach(notices.sections) { section in
                Section(section.title) {
                    ForEach(section.groups) { g in
                        NavigationLink(value: g) {
                            Text("\(g.name) · \(g.licence)").font(HaliteType.body)
                        }
                    }
                }
            }
        }
    }
}

/// One row's packages, link, notes and licence texts, selectable for copying.
public struct LicenceTextView: View {
    let group: NoticeGroup
    let notices: Notices
    @Environment(\.haliteColors) private var colors

    public init(group: NoticeGroup, notices: Notices) {
        self.group = group
        self.notices = notices
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                Text(group.licence).font(HaliteType.titleRow)
                ForEach(group.packages, id: \.self) { p in
                    Text("\(p.name) \(p.version)" + (p.licence == group.licence ? "" : " · \(p.licence)"))
                        .font(HaliteType.detail)
                }
                if let url = group.url {
                    Text(url).font(HaliteType.caption).textSelection(.enabled)
                }
                ForEach(group.notes, id: \.self) { n in
                    Text(n).font(HaliteType.caption).foregroundStyle(colors.textMuted)
                }
                ForEach(Array(notices.texts(of: group).enumerated()), id: \.offset) { _, text in
                    Divider()
                    Text(text).font(HaliteType.caption).textSelection(.enabled)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding()
        }
        .navigationTitle(group.name)
    }
}

import SwiftUI
import AppKit

// Shared surfaces use semantic colors so contrast follows the Mac's appearance.
struct SettingsSymbol: View {
    let name: String
    var tint: Color = .accentColor
    var size: CGFloat = 30
    var body: some View {
        Image(systemName: name)
            .font(.system(size: size * 0.48, weight: .semibold))
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background(tint.gradient, in: RoundedRectangle(cornerRadius: size * 0.26))
            .accessibilityHidden(true)
    }
}

extension Color {
    /// Set apart from the window in both appearances.
    static let settingsSurface = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? NSColor(white: 1, alpha: 0.055) : NSColor(white: 0, alpha: 0.035)
    })
}

extension View {
    /// Secondary text that explains a setting; it wraps instead of being cut off.
    func settingsNote(_ font: Font = .callout) -> some View {
        self.font(font).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
    }
    /// Starts a command of the model without waiting; the model shows how it went.
    func perform(_ action: @escaping @MainActor () async -> Void) {
        Task { @MainActor in await action() }
    }
    func settingsSurface() -> some View {
        background(Color.settingsSurface, in: RoundedRectangle(cornerRadius: 12))
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(.primary.opacity(0.06), lineWidth: 1) }
    }
}

struct SettingsCard<Content: View>: View {
    let title: String
    @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            Text(title).font(.system(size: 13, weight: .semibold)).padding(.leading, 4)
                .accessibilityAddTraits(.isHeader)
            VStack(alignment: .leading, spacing: 14) { content }
                .padding(16).frame(maxWidth: .infinity, alignment: .leading)
                .settingsSurface()
        }
    }
}

struct SettingsPage<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 26) { content }
                .frame(maxWidth: 680)
                .padding(.horizontal, 32).padding(.top, 4).padding(.bottom, 32)
                .frame(maxWidth: .infinity)
        }
    }
}

struct SettingsSearch: View {
    let label: String
    @Binding var text: String
    var identifier: String? = nil
    var prompt = "読みまたは表記を検索"
    var body: some View {
        HStack(spacing: 9) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary).accessibilityHidden(true)
            TextField(prompt, text: $text)
                .textFieldStyle(.plain).accessibilityLabel(label).accessibilityIdentifier(identifier ?? label)
            if !text.isEmpty {
                Button { text = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary) }
                    .buttonStyle(.plain).accessibilityLabel("検索をクリア")
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 10)
        .settingsSurface()
    }
}

/// One key, drawn as the top of a keycap.
private struct SettingsKeyCap: View {
    let label: String
    var body: some View {
        Text(label).font(.system(size: 12, weight: .medium, design: .rounded))
            .padding(.horizontal, 8).frame(minWidth: 26, minHeight: 23)
            .background {
                RoundedRectangle(cornerRadius: 6).fill(.primary.opacity(0.16))
                RoundedRectangle(cornerRadius: 6).fill(Color(nsColor: .windowBackgroundColor)).padding(.bottom, 1.5)
                RoundedRectangle(cornerRadius: 6).strokeBorder(.primary.opacity(0.13), lineWidth: 0.5)
            }
    }
}

struct SettingsKeyRow: View {
    let title: String
    let keys: [String]
    var body: some View {
        HStack(spacing: 16) {
            Text(title)
            Spacer(minLength: 8)
            HStack(spacing: 5) { ForEach(keys, id: \.self) { SettingsKeyCap(label: $0) } }
        }
        .frame(minHeight: 24)
        .accessibilityElement(children: .combine)
    }
}

struct SettingsToggleRow: View {
    let title: String
    let detail: String
    let identifier: String
    @Binding var value: Bool
    var body: some View {
        HStack(alignment: .top, spacing: 24) {
            VStack(alignment: .leading, spacing: 5) {
                Text(title).fontWeight(.medium)
                Text(detail).settingsNote()
            }
            Spacer(minLength: 0)
            Toggle(title, isOn: $value).labelsHidden().toggleStyle(.switch).controlSize(.small)
                .accessibilityIdentifier(identifier)
        }
        .accessibilityElement(children: .contain)
    }
}

struct SettingsEmptyState: View {
    let title: String
    let detail: String
    let symbol: String
    let tint: Color
    let actionTitle: String?
    let actionID: String
    let action: () -> Void
    var body: some View {
        VStack(spacing: 12) {
            Image(systemName: symbol).font(.system(size: 25, weight: .light))
                .foregroundStyle(tint).frame(width: 54, height: 54)
                .background(tint.opacity(0.09), in: RoundedRectangle(cornerRadius: 16))
                .accessibilityHidden(true)
            VStack(spacing: 5) {
                Text(title).font(.system(size: 15, weight: .semibold))
                Text(detail).font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
            if let actionTitle {
                Button(actionTitle, action: action).buttonStyle(.bordered)
                    .accessibilityIdentifier(actionID)
            }
        }
        .padding(20).frame(maxWidth: .infinity, minHeight: 190)
    }
}

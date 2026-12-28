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

struct SettingsCard<Content: View>: View {
    let title: String
    let symbol: String
    var tint: Color = .accentColor
    @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 10) {
                Image(systemName: symbol).font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(tint).frame(width: 20).accessibilityHidden(true)
                Text(title).font(.system(size: 14, weight: .semibold)).accessibilityAddTraits(.isHeader)
            }
            content
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 14))
        .overlay { RoundedRectangle(cornerRadius: 14).strokeBorder(.primary.opacity(0.07), lineWidth: 1) }
    }
}

struct SettingsPage<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) { content }
                .frame(maxWidth: 780)
                .padding(24)
                .frame(maxWidth: .infinity)
        }
    }
}

struct SettingsSearch: View {
    let label: String
    @Binding var text: String
    var identifier: String? = nil
    var body: some View {
        HStack(spacing: 9) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary).accessibilityHidden(true)
            TextField("読みまたは表記を検索", text: $text)
                .textFieldStyle(.plain).accessibilityLabel(label).accessibilityIdentifier(identifier ?? label)
            if !text.isEmpty {
                Button { text = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary) }
                    .buttonStyle(.plain).accessibilityLabel("検索をクリア")
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 10)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 10))
        .overlay { RoundedRectangle(cornerRadius: 10).strokeBorder(.primary.opacity(0.08), lineWidth: 1) }
    }
}

struct SettingsKeyRow: View {
    let title: String
    let keys: String
    var body: some View {
        HStack(spacing: 16) {
            Text(title)
            Spacer(minLength: 8)
            Text(keys).font(.system(size: 12, weight: .medium, design: .monospaced))
                .foregroundStyle(.secondary).multilineTextAlignment(.trailing)
                .padding(.horizontal, 9).padding(.vertical, 5)
                .background(.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 6))
        }
        .frame(minHeight: 30)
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
                Text(detail).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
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

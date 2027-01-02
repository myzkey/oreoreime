import SwiftUI
import Domain

struct AppearanceView: View {
    @AppStorage(Preferences.panelTransparency.key) private var panelTransparency = Preferences.panelTransparency.defaultValue
    @AppStorage(Preferences.panelAnimation.key) private var panelAnimation = Preferences.panelAnimation.defaultValue
    @AppStorage(Preferences.panelHorizontal.key) private var panelHorizontal = Preferences.panelHorizontal.defaultValue
    @AppStorage(Preferences.panelMarksRegistered.key) private var panelMarksRegistered = Preferences.panelMarksRegistered.defaultValue
    var body: some View {
        SettingsPage {
            PanelPreview(transparency: panelTransparency, animates: panelAnimation, horizontal: panelHorizontal)
            SettingsCard(title: "候補パネル") {
                HStack(spacing: 14) {
                    Text("透明度").fontWeight(.medium)
                    // Rounded here instead of with `step`, which draws tick marks.
                    Slider(value: Binding(get: { panelTransparency }, set: { panelTransparency = ($0 * 20).rounded() / 20 }), in: 0...1) { Text("候補パネルの透明度") }
                        .labelsHidden().accessibilityIdentifier("settings.panel.transparency")
                    Text(panelTransparency, format: .percent.precision(.fractionLength(0)))
                        .monospacedDigit().foregroundStyle(.secondary).frame(width: 46, alignment: .trailing)
                }
                Divider()
                HStack {
                    Text("候補の並べ方").fontWeight(.medium)
                    Spacer()
                    Picker("候補の並べ方", selection: $panelHorizontal) {
                        Text("縦").tag(false)
                        Text("横").tag(true)
                    }.labelsHidden().pickerStyle(.segmented).fixedSize().accessibilityIdentifier("settings.panel.horizontal")
                }
                Divider()
                SettingsToggleRow(title: "アニメーション", detail: "候補の表示・選択・ページ送り・確定などをなめらかに動かします。macOSの「視差効果を減らす」がオンのときは動きません。",
                    identifier: "settings.panel.animation", value: $panelAnimation)
                Divider()
                SettingsToggleRow(title: "ユーザ辞書の言葉に印をつける", detail: "候補の横に本のアイコンと、注釈があればその始めを表示します。",
                    identifier: "settings.panel.marksRegistered", value: $panelMarksRegistered)
            }
            Text("次に候補を表示したときから反映されます。")
                .font(.caption).foregroundStyle(.secondary).padding(.leading, 4)
        }
    }
}

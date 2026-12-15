import SwiftUI
import AppKit

enum Finish {
    static let graphite = Color(red: 23/255, green: 25/255, blue: 28/255)
    static let steel = Color(red: 41/255, green: 44/255, blue: 48/255)
    static let silver = Color(red: 225/255, green: 227/255, blue: 229/255)
    static let oxide = Color(red: 173/255, green: 114/255, blue: 80/255)
    static let rust = Color(red: 187/255, green: 130/255, blue: 95/255)
    static let secondary = Color(red: 176/255, green: 181/255, blue: 188/255)
    static let panel = Color(red: 30/255, green: 33/255, blue: 37/255)
    static let separator = silver.opacity(0.14)
    static let selection = oxide.opacity(0.30)
    static let hover = silver.opacity(0.07)
    static let focus = rust
    static let gap: CGFloat = 8
    static let inset: CGFloat = 16
    static let radius: CGFloat = 7
    static let section = Font.system(size: 11, weight: .semibold)
    static let title = Font.system(size: 24, weight: .semibold)
    static let value = Font.system(size: 13)
    static var rule: some View { Rectangle().fill(separator).frame(height: 1) }
}

struct CaptionLabel: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View {
        Text(text.uppercased()).font(Finish.section).tracking(1.3).foregroundStyle(Finish.secondary)
    }
}

final class HoverState: ObservableObject { @Published var active = false }

struct DeckButton: ButtonStyle {
    var primary = false
    @Environment(\.isEnabled) private var enabled
    @Environment(\.isFocused) private var focused
    @StateObject private var hover = HoverState()
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: primary ? 17 : 14, weight: .medium))
            .frame(width: primary ? 44 : 32, height: primary ? 36 : 32)
            .foregroundStyle(primary ? Finish.graphite : Finish.silver)
            .background(primary ? Finish.silver : Color.clear)
            .background(hover.active ? Finish.hover : Color.clear)
            .clipShape(RoundedRectangle(cornerRadius: Finish.radius))
            .overlay(RoundedRectangle(cornerRadius: Finish.radius).stroke(focused || (primary && hover.active) ? Finish.focus : .clear, lineWidth: 2))
            .contentShape(Rectangle())
            .opacity(enabled ? (configuration.isPressed ? 0.65 : 1) : 0.38)
            .onHover { hover.active = $0 }
    }
}

struct RecordingFields: View {
    let rows: [(String, String)]
    var body: some View {
        Grid(alignment: .topLeading, horizontalSpacing: Finish.inset, verticalSpacing: 10) {
            ForEach(rows, id: \.0) { key, value in
                GridRow(alignment: .firstTextBaseline) {
                    Text(key).foregroundStyle(Finish.secondary).fixedSize()
                    Text(value).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }.font(Finish.value)
    }
}

struct WindowFrame: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView {
        let anchor = NSView()
        DispatchQueue.main.async {
            guard let window = anchor.window else { return }
            window.setFrameAutosaveName("RustInPeace.Main")
            window.backgroundColor = NSColor(Finish.graphite)
        }
        return anchor
    }
    func updateNSView(_ view: NSView, context: Context) {}
}

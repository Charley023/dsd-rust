// Standalone AppKit diagnostic. See docs/PLAYLIST_LAYOUT.md.
// Run each case in its own process so log suppression cannot mask a result.
import AppKit

@MainActor
private class PlaylistRows: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    // Stable IDs. Each album is followed by 18 tracks when open.
    let albums = [0, 100, 200, 300]
    var visible = [Int]()
    let width: CGFloat = 280

    func numberOfRows(in tableView: NSTableView) -> Int { visible.count }

    func label(_ id: Int) -> NSTextField {
        let title = id % 100 == 0 ? "Album \(id)" : "Track \(id) " + String(repeating: "Long movement title ", count: 5)
        let view = NSTextField(wrappingLabelWithString: title)
        view.font = .systemFont(ofSize: 14)
        view.preferredMaxLayoutWidth = width
        return view
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        label(visible[row])
    }
}

@MainActor
private class GroupQueries: PlaylistRows {
    // The presence of this optional callback is the only difference from the control.
    func tableView(_ tableView: NSTableView, isGroupRow row: Int) -> Bool { false }
}

@MainActor
private final class MeasuredRows: GroupQueries {
    var heights = [Int: CGFloat]()

    func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
        heights[visible[row]]!
    }
}

@main @MainActor
struct PlaylistLayoutProbe {
    static func settle() { RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.15)) }

    static func main() {
        let rows: PlaylistRows
        switch CommandLine.arguments.dropFirst().first {
        case "control", "heights-first": rows = PlaylistRows()
        case "group": rows = GroupQueries()
        case "measured": rows = MeasuredRows()
        default: fatalError("Pass control, heights-first, group or measured")
        }
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.finishLaunching()
        let window = NSWindow(contentRect: NSRect(x: -3000, y: 300, width: 370, height: 350),
                              styleMask: .borderless, backing: .buffered, defer: false)
        let scroll = NSScrollView(frame: window.contentView!.bounds)
        let table = NSTableView(frame: scroll.bounds)
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("title"))
        column.width = 345
        table.addTableColumn(column)
        table.headerView = nil
        rows.visible = rows.albums
        let expanded = rows.albums.flatMap { album in (0...18).map { album + $0 } }
        let tracks = IndexSet(expanded.indices.filter { expanded[$0] % 100 != 0 })
        if let measured = rows as? MeasuredRows {
            for id in expanded { measured.heights[id] = ceil(measured.label(id).fittingSize.height) }
        }
        let heightsFirst = CommandLine.arguments[1] == "heights-first"
        if heightsFirst { table.usesAutomaticRowHeights = true }
        table.delegate = rows
        table.dataSource = rows
        if !heightsFirst { table.usesAutomaticRowHeights = !(rows is MeasuredRows) }
        scroll.hasVerticalScroller = true
        scroll.documentView = table
        window.contentView = scroll
        window.orderFrontRegardless()
        table.reloadData()
        settle()
        table.selectRowIndexes(IndexSet(integer: 3), byExtendingSelection: false)

        for _ in 0..<3 {
            rows.visible = expanded
            table.beginUpdates()
            table.insertRows(at: tracks, withAnimation: [])
            table.endUpdates()
            settle()
            precondition(table.numberOfRows == 76 && expanded[table.selectedRow] == rows.albums.last)
            let header = table.rect(ofRow: 0).height
            let track = table.rect(ofRow: 1).height
            print("Expanded 76 rows. Header \(header) pt, track \(track) pt.")
            precondition(track > header)
            rows.visible = rows.albums
            table.beginUpdates()
            table.removeRows(at: tracks, withAnimation: [])
            table.endUpdates()
            settle()
            precondition(table.numberOfRows == 4 && table.selectedRow == 3)
        }
        window.orderOut(nil)
    }
}

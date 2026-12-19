//
// CollectionExportFile.swift
// Export
//
// The suggested file name and the write to the user's chosen destination (PX-094; §26).
// Platform-neutral: NEVER import AppKit or Cocoa in this target.
//
// §26: "server paths are never interpreted as local paths". The only server text that reaches a
// file name is a collection's label, reduced to a suggestion of letters, digits, `-` and `_`
// that the user sees in the Save panel and may change. The file is written only to the URL the
// user chose, as a new private (0600) file in that URL's directory renamed over the destination,
// so a link already at the destination is replaced, never followed, and a failed write leaves
// nothing behind.
//

import Darwin
import Foundation

/// The file name the Save panel suggests for an export.
public enum CollectionExportFilename {
    /// The most characters taken from a label.
    public static let maxStemLength = 64

    /// `<stem>-export.<ext>`. The stem is the label's ASCII letters and digits, with every other
    /// run of characters (separators, dots, spaces, controls, other scripts) turned into one `-`,
    /// trimmed of `-` and cut to `maxStemLength`; `collection-<node>` when nothing is left. The
    /// result never holds a path separator, `..`, a leading dot, a control character or a colon.
    public static func suggested(label: String?, nodeID: UInt64, format: CollectionExportFormat) -> String {
        var stem = ""
        var pendingDash = false
        for scalar in (label ?? "").unicodeScalars {
            let isSafe = scalar.isASCII
                && (CharacterSet.alphanumerics.contains(scalar) || scalar == "_")
            if isSafe {
                if pendingDash, !stem.isEmpty {
                    stem.append("-")
                }
                pendingDash = false
                stem.unicodeScalars.append(scalar)
                if stem.count >= maxStemLength { break }
            } else {
                pendingDash = true
            }
        }
        stem = String(stem.prefix(maxStemLength))
        while stem.hasSuffix("-") { stem.removeLast() }
        if stem.isEmpty {
            stem = "collection-\(nodeID)"
        }
        return "\(stem)-export.\(format.fileExtension)"
    }
}

/// Writes an export to the destination the user chose, and nowhere else.
public enum CollectionExportFileWriter {
    /// Writes `data` to `destination`, which must be a `file:` URL whose directory exists and
    /// which is not itself a directory. The bytes go to a new 0600 file created exclusively in
    /// that directory (never following a link), are synced, and the file is renamed over
    /// `destination`. On any failure the temporary file is removed and the destination is left as
    /// it was.
    public static func write(_ data: Data, to destination: URL) throws {
        guard destination.isFileURL else {
            throw CollectionExportError.invalidDestination("not a file location")
        }
        let path = destination.standardizedFileURL.path
        let name = (path as NSString).lastPathComponent
        guard !name.isEmpty, name != "/", name != ".", name != ".." else {
            throw CollectionExportError.invalidDestination("no file name")
        }
        let directory = (path as NSString).deletingLastPathComponent
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: directory, isDirectory: &isDirectory), isDirectory.boolValue else {
            throw CollectionExportError.invalidDestination("its folder does not exist")
        }
        var status = stat()
        if lstat(path, &status) == 0, (status.st_mode & S_IFMT) == S_IFDIR {
            throw CollectionExportError.invalidDestination("it is a folder")
        }

        let temporary = (directory as NSString).appendingPathComponent(".srui-export-\(UUID().uuidString).tmp")
        let descriptor = open(temporary, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard descriptor >= 0 else {
            throw CollectionExportError.writeFailed(String(cString: strerror(errno)))
        }
        var failure: String?
        data.withUnsafeBytes { buffer in
            var offset = 0
            while offset < buffer.count {
                let written = Darwin.write(descriptor, buffer.baseAddress! + offset, buffer.count - offset)
                if written < 0 {
                    if errno == EINTR { continue }
                    failure = String(cString: strerror(errno))
                    return
                }
                offset += written
            }
        }
        if failure == nil, fsync(descriptor) != 0 {
            failure = String(cString: strerror(errno))
        }
        if close(descriptor) != 0, failure == nil {
            failure = String(cString: strerror(errno))
        }
        if failure == nil, rename(temporary, path) != 0 {
            failure = String(cString: strerror(errno))
        }
        if let failure {
            unlink(temporary)
            throw CollectionExportError.writeFailed(failure)
        }
    }
}

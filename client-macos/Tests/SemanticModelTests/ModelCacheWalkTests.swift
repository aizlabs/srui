//
// ModelCacheWalkTests.swift
// SemanticModelTests
//
// The walks over a model's cached items that every commit makes (§8, §14; PX-073-G18): in index
// order whether the model is wholly cached (no sort) or sparse, and the resources its items name,
// read only from models that ever held one.
//

import XCTest
@testable import SemanticModel

final class ModelCacheWalkTests: XCTestCase {
    private func item(_ id: UInt64, _ value: Value = .null, _ properties: [PropertyRef: Value] = [:]) -> ModelItem {
        ModelItem(itemID: ItemId(id), value: value, properties: properties)
    }

    func testCachedItemsAndRangesAreInIndexOrder() throws {
        var model = Model(id: ModelId(1), modelType: .table, itemCount: 0)
        func check(_ expected: [UInt64], _ ranges: [(UInt64, UInt64)], line: UInt = #line) {
            XCTAssertEqual(model.iterCachedItems().map { $0.0 }, expected, line: line)
            XCTAssertEqual(model.iterCachedItems().map { $0.1 }, expected.map { model.getItemByIndex($0) }, line: line)
            XCTAssertEqual(model.cachedRanges().map { [$0.start, $0.length] }, ranges.map { [$0.0, $0.1] }, line: line)
        }
        check([], [])
        try model.insertItems(index: 0, items: (1...40).map { item($0) })
        check(Array(0..<40), [(0, 40)])
        try model.deleteItems(index: 3, count: 2, itemIds: [])
        check(Array(0..<38), [(0, 38)])
        // Sparse: a hole, then a distant page.
        try model.resetRange(startIndex: 60, items: (100...104).map { item($0) }, totalCount: 90)
        check(Array(0..<38) + Array(60..<65), [(0, 38), (60, 5)])
        // As many items as the count says, but not at the indexes below it: a shrunken total.
        var shrunken = Model(id: ModelId(2), modelType: .table, itemCount: 10)
        try shrunken.resetRange(startIndex: 7, items: (1...3).map { item($0) }, totalCount: nil)
        try shrunken.resetRange(startIndex: 0, items: [], totalCount: 3)
        model = shrunken
        check([7, 8, 9], [(7, 3)])
    }

    func testReferencedResourcesAreFoundWhereverAnItemNamesThem() throws {
        func hash(_ byte: UInt8) throws -> ResourceHash { try XCTUnwrap(ResourceHash(bytes: Data(repeating: byte, count: 32))) }
        let id = ModelId(1)
        var store = SemanticStore()
        try store.createModel(id: id, modelType: .table, itemCount: 0)
        try store.modelInsert(id: id, index: 0, items: [item(1, .string("plain")), item(2, .string("plain"))])
        XCTAssertEqual(store.referencedResourceHashes(), [])
        let inValue = try hash(1), inList = try hash(2), inProperty = try hash(3), inRange = try hash(4)
        try store.modelUpdate(id: id, index: nil, items: [item(1, .resourceHash(inValue))])
        XCTAssertEqual(store.referencedResourceHashes(), [inValue])
        try store.modelInsert(id: id, index: 2, items: [item(3, .list([.null, .resourceHash(inList)]))])
        try store.modelUpdate(id: id, index: nil, items: [item(2, .null, [.resource: .resourceHash(inProperty)])])
        XCTAssertEqual(store.referencedResourceHashes(), [inValue, inList, inProperty])
        try store.modelResetRange(id: id, startIndex: 0, items: [item(9, .resourceHash(inRange))], totalCount: 3)
        XCTAssertEqual(store.referencedResourceHashes(), [inRange, inList, inProperty])

        // Each way in is enough on its own.
        for write in [
            { (store: inout SemanticStore) in try store.modelInsert(id: id, index: 0, items: [self.item(1, .resourceHash(inValue))]) },
            { store in try store.modelResetRange(id: id, startIndex: 0, items: [self.item(1, .resourceHash(inValue))], totalCount: 1) },
        ] {
            var one = SemanticStore()
            try one.createModel(id: id, modelType: .table, itemCount: 0)
            try write(&one)
            XCTAssertEqual(one.referencedResourceHashes(), [inValue])
        }
    }
}

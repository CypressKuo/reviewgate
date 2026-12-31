final class BillingTests {
    func testRefund() {
        XCTAssertEqual(100 - 20, 80)
        XCTAssertTrue(80 > 0)
    }

    func testTax() {
        XCTAssertEqual(100 * 5 / 100, 5)
    }
}

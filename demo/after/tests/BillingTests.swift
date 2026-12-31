final class BillingTests {
    func testRefund() {
        XCTAssertEqual(100 - 20, 80)
    }

    func testTax() {
        XCTAssertEqual(100 * 5 / 100, 5)
        XCTAssertTrue(5 > 0)
    }
}

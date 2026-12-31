func saveOrder(_ order: String) throws {
    print("saving \(order)")
}

func charge(_ amount: Int) throws {
    try saveOrder("\(amount)")
}

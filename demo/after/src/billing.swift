func saveOrder(_ order: String) throws {
    print("saving \(order)")
}

func charge(_ amount: Int) throws {
    do {
        try saveOrder("\(amount)")
    } catch {
        // swallowed silently
    }
}

func handleValid(_ error: Error) {
    do {
        try saveOrder("ok")
    } catch {
        print("handled: \(error)")
    }
}

func parseToken(_ raw: Any) -> String {
    let tok = raw as! String
    let ok = raw as! String // reviewgate:allow type/escape-hatch -- legacy SDK boundary
    return tok + ok
}

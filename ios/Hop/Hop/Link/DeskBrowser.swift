import Foundation
import Network
import Observation

/// A PC advertising Hop over Bonjour.
struct DiscoveredDesk: Identifiable, Hashable {
    let id: String
    let name: String
    let endpoint: NWEndpoint
    let host: String?
    let port: UInt16?

    init?(_ result: NWBrowser.Result) {
        guard case let .bonjour(txt) = result.metadata else { return nil }
        let fields = txt.dictionary
        guard let id = fields["id"], !id.isEmpty else { return nil }
        var serviceName = "PC"
        if case let .service(name, _, _, _) = result.endpoint { serviceName = name }
        self.id = id
        self.name = fields["n"] ?? serviceName
        self.endpoint = result.endpoint
        self.host = fields["h"]
        self.port = fields["p"].flatMap(UInt16.init)
    }
}

private func makeBrowser() -> NWBrowser {
    let parameters = NWParameters()
    parameters.includePeerToPeer = false
    return NWBrowser(for: .bonjourWithTXTRecord(type: LinkProtocol.serviceType, domain: nil), using: parameters)
}

private func isLocalNetworkDenied(_ error: NWError) -> Bool {
    // kDNSServiceErr_PolicyDenied: the user hasn't allowed Local Network access.
    if case let .dns(code) = error, code == -65570 { return true }
    return false
}

/// Live list of PCs on the network, for the setup flow.
@MainActor
@Observable
final class DeskBrowser {
    private(set) var desks: [DiscoveredDesk] = []
    private(set) var localNetworkDenied = false
    private var browser: NWBrowser?

    func start() {
        guard browser == nil else { return }
        let browser = makeBrowser()
        browser.browseResultsChangedHandler = { [weak self] results, _ in
            let desks = results.compactMap(DiscoveredDesk.init).sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
            Task { @MainActor in self?.desks = desks }
        }
        browser.stateUpdateHandler = { [weak self] state in
            let denied: Bool
            switch state {
            case let .waiting(error), let .failed(error): denied = isLocalNetworkDenied(error)
            case .ready: denied = false
            default: return
            }
            Task { @MainActor in self?.localNetworkDenied = denied }
        }
        browser.start(queue: .main)
        self.browser = browser
    }

    func stop() {
        browser?.cancel()
        browser = nil
    }
}

enum DeskLocator {
    /// Ways to reach a paired PC, best first: its live Bonjour service, then
    /// the last address it advertised (for networks that drop multicast).
    static func endpoints(for desk: DeskPairing, browseFor seconds: Double = 2.5) async -> (endpoints: [NWEndpoint], found: DiscoveredDesk?) {
        let found: DiscoveredDesk? = await withCheckedContinuation { continuation in
            let once = ResumeOnce()
            let browser = makeBrowser()
            browser.browseResultsChangedHandler = { results, _ in
                guard let match = results.compactMap(DiscoveredDesk.init).first(where: { $0.id == desk.deskId }) else { return }
                if once.claim() {
                    browser.cancel()
                    continuation.resume(returning: match)
                }
            }
            browser.start(queue: .main)
            DispatchQueue.main.asyncAfter(deadline: .now() + seconds) {
                if once.claim() {
                    browser.cancel()
                    continuation.resume(returning: nil)
                }
            }
        }

        var endpoints: [NWEndpoint] = []
        if let found { endpoints.append(found.endpoint) }
        let host = found?.host ?? desk.host
        let port = found?.port ?? desk.port
        if let host, let port, let nwPort = NWEndpoint.Port(rawValue: port) {
            endpoints.append(.hostPort(host: NWEndpoint.Host(host), port: nwPort))
        }
        return (endpoints, found)
    }
}

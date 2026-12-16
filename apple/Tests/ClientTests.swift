import Foundation

@main
struct ClientTests {
    static func main() async throws {
        precondition(Pairing.normalize("  abc 234\n") == "ABC234")
        precondition(Pairing.normalize("0aBC1A") == nil)
        precondition(Pairing.normalize("ABC2345") == nil)
        let row = Device(id: "1", deviceName: "PC", os: "windows", virtualIp: "10.144.15.2",
                         allowRemote: true, lastSeenAt: 10)
        precondition(row.isOnline(at: 100) && !row.isOnline(at: 101))
        precondition(!row.canControl(myID: "1", now: 43))
        precondition(row.canControl(myID: "2", now: 43))
        for invalid in ["127.0.0.1", "10.145.1.1", "10.144.256.0", "10.144.2.2:8000", "10.144.05.2",
                        "10.144.0.0", "10.144.255.255"] {
            precondition(!Device.isMeshAddress(invalid))
        }

        let url = try StreamPlan(streamPort: 48191, tier: .init(width: 1920, height: 1080, fps: 60, bitrateKbps: 3000))
            .viewerURL(localPort: 52345, secret: "a+b&=", name: "家 + A", quality: .auto, hevc: true)
        precondition(url.host == "127.0.0.1" && url.port == 52345 && url.path == "/stream")
        precondition(url.absoluteString.contains("secret=a%2Bb%26%3D"))
        precondition(url.absoluteString.contains("controller=%E5%AE%B6%20%2B%20A"))
        precondition(url.absoluteString.contains("abr=1") && url.absoluteString.contains("bitrate=3000"))
        let address: String = try await Core.call("address", ["id": "desk"])
        precondition(address.hasPrefix("10.144.") && address.hasSuffix("/16"))
        do {
            let _: String = try await Core.call("login", ["password": "redact-me"])
            fatalError("Invalid request accepted")
        } catch {
            precondition(!error.localizedDescription.contains("redact-me"))
        }
        print("Client tests passed")
    }
}

import Foundation

@main
struct ClientTests {
    static func main() async throws {
        precondition(Pairing.normalize("  abc 234\n") == "ABC234")
        precondition(Pairing.normalize("0aBC1A") == nil)
        precondition(Pairing.normalize("ABC2345") == nil)
        precondition(Pairing.isScreenShare(Pairing.screenShareName("iPad")))
        precondition(!Pairing.isScreenShare("iOS 开发用 Mac"))
        precondition(!Pairing.isScreenShare(nil))
        let row = Device(id: "1", deviceName: "PC", os: "windows", virtualIp: "10.144.15.2",
                         allowRemote: true, lastSeenAt: 10)
        precondition(row.isOnline(at: 100) && !row.isOnline(at: 101))
        precondition(!row.canControl(myID: "1", now: 43))
        precondition(row.canControl(myID: "2", now: 43))
        let mobile = Device(id: "1", deviceName: "iPad", os: "ios", virtualIp: "10.144.15.2",
                            allowRemote: true, lastSeenAt: 10)
        precondition(!mobile.canControl(myID: "2", now: 43), "iOS requires a view-only pairing code")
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
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let nearby = try decoder.decode(LANState.self, from: Data(#"""
        {"local_ips":["192.168.1.4"],"peers":[
          {"device_id":"1","device_name":"PC","os":"windows","lan_ip":"192.168.1.5",
           "gateway_port":48192,"allow_remote":true,"busy":false,"same_account":true,"discoverable":false},
          {"device_id":"2","device_name":"Guest","os":"windows","lan_ip":"192.168.1.7",
           "gateway_port":48190,"allow_remote":true,"busy":true,"same_account":false,"discoverable":true}
        ]}
        """#.utf8))
        var offline = row
        offline.lanIps = ["192.168.1.4", "192.168.1.5", "127.0.0.1", "192.168.1.6"]
        let lan = nearby.target(for: offline)
        precondition(lan.ips == ["192.168.1.5", "192.168.1.6"])
        precondition(lan.gatewayPort == 48192)
        precondition(offline.canControl(myID: "3", now: 500, lan: lan))
        precondition(!mobile.canControl(myID: "3", now: 500, lan: lan))
        precondition(!offline.canControl(myID: "1", now: 500, lan: lan))
        precondition(nearby.nearby(excluding: [offline]).map(\.deviceId) == ["2"])
        let direct = try decoder.decode(StreamPlan.self, from: Data(#"""
        {"route":"lan","target_ip":"192.168.1.5","stream_port":48191,"rtt_ms":1.2,
         "tier":{"width":0,"height":0,"fps":60,"bitrate_kbps":35000}}
        """#.utf8))
        let directURL = try direct.viewerURL(secret: "one+time", name: "Mac", quality: .lan, hevc: true, viewOnly: true)
        precondition(directURL.host == "192.168.1.5" && directURL.port == 48191)
        precondition(ViewerEndpoint(directURL)?.isLAN == true && ViewerEndpoint(directURL)?.viewOnly == true)
        precondition(ViewerEndpoint(directURL)?.measuredRTT == 1.2)
        precondition(ViewerEndpoint(directURL)?.url(.clipboard).host == directURL.host)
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

import Foundation
import Security

/// Only the rotating refresh token survives a launch. OTPs, passwords and
/// network secrets never enter UserDefaults or the keychain.
enum Keychain {
    private static let savedLogin = "hasSavedLogin"

    private static var item: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: Bundle.main.bundleIdentifier ?? "men.xiaojiu.deskkite",
         kSecAttrAccount as String: "refresh-token"]
    }

    static func load() throws -> String? {
        guard UserDefaults.standard.bool(forKey: savedLogin) else { return nil }
        var query = item
        query[kSecReturnData as String] = true
        var value: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &value)
        guard status != errSecItemNotFound else {
            UserDefaults.standard.removeObject(forKey: savedLogin)
            return nil
        }
        guard status == errSecSuccess, let data = value as? Data else {
            throw DeskError("无法读取钥匙串，请解锁后重试")
        }
        return String(data: data, encoding: .utf8)
    }

    static func save(_ token: String?) throws {
        guard let token else {
            guard UserDefaults.standard.bool(forKey: savedLogin) else { return }
            UserDefaults.standard.removeObject(forKey: savedLogin)
            let status = SecItemDelete(item as CFDictionary)
            guard status == errSecSuccess || status == errSecItemNotFound else {
                throw DeskError("无法移除钥匙串中的登录信息")
            }
            return
        }
        let changes = [kSecValueData as String: Data(token.utf8)]
        var status = SecItemUpdate(item as CFDictionary, changes as CFDictionary)
        if status == errSecItemNotFound {
            var attributes = item
            attributes[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            attributes[kSecValueData as String] = Data(token.utf8)
            status = SecItemAdd(attributes as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw DeskError("无法保存登录信息，请检查钥匙串权限或取消「记住登录状态」") }
        UserDefaults.standard.set(true, forKey: savedLogin)
    }
}

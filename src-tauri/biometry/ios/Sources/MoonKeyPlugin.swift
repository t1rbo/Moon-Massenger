// SPDX-License-Identifier: MPL-2.0
import Foundation
import LocalAuthentication
import Security
import Tauri

private struct Enrollment: Decodable { let key: String }

final class MoonKeyPlugin: Plugin {
    private let flag = "moon.local.biometry"
    private var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "app.moonchat.mobile.local",
         kSecAttrAccount as String: "profile-v1"]
    }

    @objc func status(_ invoke: Invoke) {
        let available = LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
        invoke.resolve(["available": available, "enabled": UserDefaults.standard.bool(forKey: flag)])
    }

    private func remove() -> Bool {
        let result = SecItemDelete(query as CFDictionary)
        guard result == errSecSuccess || result == errSecItemNotFound else { return false }
        UserDefaults.standard.removeObject(forKey: flag)
        return true
    }

    @objc func disable(_ invoke: Invoke) {
        guard remove() else { invoke.reject("disable"); return }
        invoke.resolve(["enabled": false])
    }

    @objc func enable(_ invoke: Invoke) {
        guard let args = try? invoke.parseArgs(Enrollment.self) else { invoke.reject("invalid"); return }
        let context = LAContext()
        context.localizedFallbackTitle = ""
        context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics,
                               localizedReason: "Включить быстрый вход в Moon") { success, _ in
            defer { context.invalidate() }
            guard success, let acl = SecAccessControlCreateWithFlags(nil,
                    kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, .biometryCurrentSet, nil),
                  self.remove() else { invoke.reject("unavailable"); return }
            var item = self.query
            item[kSecAttrAccessControl as String] = acl
            item[kSecValueData as String] = Data(args.key.utf8)
            guard SecItemAdd(item as CFDictionary, nil) == errSecSuccess else {
                invoke.reject("key unavailable")
                return
            }
            UserDefaults.standard.set(true, forKey: self.flag)
            invoke.resolve(["enabled": true])
        }
    }

    @objc func unlock(_ invoke: Invoke) {
        DispatchQueue.global(qos: .userInitiated).async {
            let context = LAContext()
            context.localizedFallbackTitle = ""
            context.localizedReason = "Открыть локальный профиль Moon"
            defer { context.invalidate() }
            var request = self.query
            request[kSecReturnData as String] = true
            request[kSecUseAuthenticationContext as String] = context
            var result: CFTypeRef?
            guard SecItemCopyMatching(request as CFDictionary, &result) == errSecSuccess,
                  let data = result as? Data, let key = String(data: data, encoding: .utf8) else {
                invoke.reject("unavailable")
                return
            }
            invoke.resolve(["key": key])
        }
    }
}

@_cdecl("init_plugin_moonkey")
public func initMoonKey() -> Plugin { MoonKeyPlugin() }

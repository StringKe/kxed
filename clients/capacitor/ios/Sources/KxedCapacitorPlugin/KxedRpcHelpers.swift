import Foundation
#if canImport(Capacitor)
import Capacitor
#endif

final class KxedActiveRpcStream {
    let callId: String
    let procedureName: String
    var dataTask: URLSessionDataTask?
    var wsTask: URLSessionWebSocketTask?
    var buffer = Data()
    var unackedCount = 0
    var cancelled = false
    var pausedForBackpressure = false
    var expectedKind: String?
    var startCall: CAPPluginCall?
    var startResolved = false

    init(callId: String, procedureName: String) {
        self.callId = callId
        self.procedureName = procedureName
    }
}

enum KxedRpcHelpers {
    static func buildHttpRequest(
        name: String,
        call: CAPPluginCall,
        baseUrl: URL?,
        defaultApiVersion: Int?,
        keychain: KxedKeychainStore
    ) -> URLRequest? {
        guard let baseUrl else { return nil }
        let safePath = name.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        let endpoint = baseUrl.appendingPathComponent("_rpc").appendingPathComponent(safePath)
        var request = URLRequest(url: endpoint)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")

        if let headers = call.getObject("headers") {
            for (k, v) in headers {
                if let str = v as? String, k.lowercased() != "authorization" {
                    request.setValue(str, forHTTPHeaderField: k)
                }
            }
        }
        if let apiVersion = call.getInt("apiVersion") ?? defaultApiVersion {
            request.setValue(String(apiVersion), forHTTPHeaderField: "X-Kxed-Api")
        }
        if let idem = call.getString("idempotencyKey"), !idem.isEmpty {
            request.setValue(idem, forHTTPHeaderField: "Idempotency-Key")
        }
        if let confirmation = call.getString("confirmation"), !confirmation.isEmpty {
            request.setValue(confirmation, forHTTPHeaderField: "X-Password-Confirmation")
        }
        if let lastEventId = call.getString("lastEventId"), !lastEventId.isEmpty {
            request.setValue(lastEventId, forHTTPHeaderField: "Last-Event-ID")
        }
        if let token = try? keychain.loadToken(), !token.isEmpty {
            request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let input = call.getAny("input"), !(input is NSNull) {
            request.httpBody = try? JSONSerialization.data(withJSONObject: input, options: [.fragmentsAllowed])
        }
        return request
    }

    static func handleCredentialLifecycle(
        procedureName: String,
        payload: Any,
        loginContracts: Set<String>,
        logoutContracts: Set<String>,
        keychain: KxedKeychainStore
    ) throws -> Any {
        if logoutContracts.contains(procedureName) {
            try keychain.clearToken()
            return stripTokenFields(from: payload)
        }
        if loginContracts.contains(procedureName) {
            if let extracted = extractTokenField(from: payload), !extracted.isEmpty {
                try keychain.saveToken(extracted)
            }
            return stripTokenFields(from: payload)
        }
        return payload
    }

    static func extractTokenField(from payload: Any) -> String? {
        guard let dict = payload as? [String: Any] else { return nil }
        for key in ["token", "access_token", "accessToken", "bearer_token"] {
            if let val = dict[key] as? String, !val.isEmpty { return val }
        }
        if let session = dict["session"] as? [String: Any] {
            for key in ["token", "access_token", "accessToken"] {
                if let val = session[key] as? String, !val.isEmpty { return val }
            }
        }
        return nil
    }

    static func stripTokenFields(from payload: Any) -> Any {
        guard var dict = payload as? [String: Any] else { return payload }
        for key in ["token", "access_token", "accessToken", "refresh_token", "refreshToken", "bearer_token"] {
            dict.removeValue(forKey: key)
        }
        if var session = dict["session"] as? [String: Any] {
            for key in ["token", "access_token", "accessToken", "refresh_token", "refreshToken"] {
                session.removeValue(forKey: key)
            }
            dict["session"] = session
        }
        return dict
    }

    static func rejectFromHttpError(call: CAPPluginCall, statusCode: Int, data: Data) {
        let fallback = statusCode == 426 ? "rpc_upgrade_required" : "rpc_failed"
        if let body = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            let code = (body["error"] as? String) ?? (body["code"] as? String) ?? fallback
            let msg = (body["message"] as? String) ?? "rpc failed with \(statusCode)"
            var enriched = body
            enriched["status"] = statusCode
            enriched["error"] = code
            enriched["code"] = code
            call.reject(msg, code, nil, enriched)
            return
        }
        kxedRejectError(call, status: statusCode, code: fallback, message: "rpc failed with \(statusCode)")
    }

    static func parseHttpErrorPayload(statusCode: Int, data: Data) -> [String: Any] {
        var body = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        let fallback = statusCode == 426 ? "rpc_upgrade_required" : "rpc_failed"
        let code = (body["error"] as? String) ?? (body["code"] as? String) ?? fallback
        body["status"] = statusCode
        body["error"] = code
        body["code"] = code
        return body
    }

    static func parseSseChunk(_ chunk: String) -> [String: Any]? {
        var eventSeq: Int?
        var dataLines: [String] = []
        for raw in chunk.split(separator: "\n", omittingEmptySubsequences: false) {
            let line = raw.replacingOccurrences(of: "\r", with: "")
            if line.hasPrefix("data:") {
                let rest = line.dropFirst(5).drop(while: { $0 == " " })
                dataLines.append(String(rest))
            } else if line.hasPrefix("id:") {
                let rest = line.dropFirst(3).trimmingCharacters(in: .whitespaces)
                if let parsed = Int(rest), parsed >= 0 { eventSeq = parsed }
            }
        }
        guard !dataLines.isEmpty,
              let jsonData = dataLines.joined(separator: "\n").data(using: .utf8),
              var frame = try? JSONSerialization.jsonObject(with: jsonData) as? [String: Any]
        else { return nil }
        if (frame["kind"] as? String) == "item", frame["seq"] == nil, let eventSeq {
            frame["seq"] = eventSeq
        }
        return frame
    }

    static func drainSseBuffer(
        stream: KxedActiveRpcStream,
        dataTask: URLSessionDataTask,
        stateQueue: DispatchQueue,
        emitFrame: (String, [String: Any]) -> Void
    ) {
        let separator = Data([0x0A, 0x0A])
        while let range = stream.buffer.range(of: separator) {
            let chunk = stream.buffer.subdata(in: 0..<range.lowerBound)
            stream.buffer.removeSubrange(0..<range.upperBound)
            guard let text = String(data: chunk, encoding: .utf8), let frame = parseSseChunk(text) else { continue }
            emitFrame(stream.callId, frame)
            let pause: Bool = stateQueue.sync {
                if (frame["kind"] as? String) == "item" { stream.unackedCount += 1 }
                if stream.unackedCount >= 256 && !stream.pausedForBackpressure {
                    stream.pausedForBackpressure = true
                    return true
                }
                return false
            }
            if pause { dataTask.suspend(); break }
        }
    }
}

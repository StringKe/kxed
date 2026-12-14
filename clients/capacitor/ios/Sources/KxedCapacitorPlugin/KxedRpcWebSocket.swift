import Foundation
#if canImport(Capacitor)
import Capacitor
#endif

extension KxedRpcHelpers {
    static func startWebSocketStream(
        name: String,
        callId: String,
        wsUrl: URL,
        call: CAPPluginCall,
        urlSession: URLSession,
        keychain: KxedKeychainStore,
        defaultApiVersion: Int?,
        stateQueue: DispatchQueue,
        registerStream: @escaping (KxedActiveRpcStream) -> Void,
        removeStream: @escaping (String) -> KxedActiveRpcStream?,
        emitFrame: @escaping (String, [String: Any]) -> Void
    ) {
        let token = try? keychain.loadToken()
        let protocols = (token?.isEmpty == false) ? "kxed-rpc, bearer.\(token!)" : "kxed-rpc"
        var request = URLRequest(url: wsUrl)
        request.setValue(protocols, forHTTPHeaderField: "Sec-WebSocket-Protocol")
        let wsTask = urlSession.webSocketTask(with: request)
        let stream = KxedActiveRpcStream(callId: callId, procedureName: name)
        stream.wsTask = wsTask
        stream.startCall = call
        registerStream(stream)
        wsTask.resume()

        var framePayload: [String: Any] = ["corr": 1, "kind": "call", "name": name]
        if let input = call.getAny("input"), !(input is NSNull) { framePayload["input"] = input }
        if let idem = call.getString("idempotencyKey"), !idem.isEmpty { framePayload["idempotency_key"] = idem }
        if let conf = call.getString("confirmation"), !conf.isEmpty { framePayload["confirmation"] = conf }
        if let apiVer = call.getInt("apiVersion") ?? defaultApiVersion { framePayload["api_version"] = apiVer }
        guard let encoded = try? JSONSerialization.data(withJSONObject: framePayload),
              let text = String(data: encoded, encoding: .utf8)
        else {
            _ = removeStream(callId)
            kxedRejectError(call, status: 400, code: "invalid_request", message: "Failed to encode WS RPC payload")
            return
        }
        wsTask.send(.string(text)) { err in
            if let err {
                _ = removeStream(callId)
                kxedRejectError(call, status: 0, code: "rpc_disconnected", message: err.localizedDescription)
                return
            }
            stream.startResolved = true
            call.resolve(["callId": callId])
            receiveNextWsFrame(stream: stream, wsTask: wsTask, stateQueue: stateQueue, removeStream: removeStream, emitFrame: emitFrame)
        }
    }

    static func receiveNextWsFrame(
        stream: KxedActiveRpcStream,
        wsTask: URLSessionWebSocketTask,
        stateQueue: DispatchQueue,
        removeStream: @escaping (String) -> KxedActiveRpcStream?,
        emitFrame: @escaping (String, [String: Any]) -> Void
    ) {
        if stateQueue.sync(execute: { stream.cancelled || stream.pausedForBackpressure }) { return }
        wsTask.receive { result in
            switch result {
            case .failure(let error):
                let wasCancelled = stateQueue.sync { stream.cancelled }
                _ = removeStream(stream.callId)
                if !wasCancelled {
                    emitFrame(stream.callId, ["kind": "error", "payload": ["status": 0, "error": "rpc_disconnected", "message": error.localizedDescription]])
                }
            case .success(let message):
                if case .string(let text) = message, let data = text.data(using: .utf8),
                   let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any], let kind = obj["kind"] as? String {
                    var frame: [String: Any] = ["kind": kind]
                    if let payload = obj["payload"] { frame["payload"] = payload }
                    if let seq = obj["seq"] { frame["seq"] = seq }
                    emitFrame(stream.callId, frame)
                    if kind == "done" || kind == "error" {
                        _ = removeStream(stream.callId)
                        wsTask.cancel(with: .normalClosure, reason: nil)
                        return
                    }
                    let paused: Bool = stateQueue.sync {
                        if kind == "item" { stream.unackedCount += 1 }
                        if stream.unackedCount >= 256 { stream.pausedForBackpressure = true; return true }
                        return false
                    }
                    if paused { return }
                }
                receiveNextWsFrame(stream: stream, wsTask: wsTask, stateQueue: stateQueue, removeStream: removeStream, emitFrame: emitFrame)
            }
        }
    }
}

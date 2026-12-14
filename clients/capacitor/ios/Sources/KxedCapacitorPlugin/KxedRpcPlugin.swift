import Foundation
import Network
#if canImport(Capacitor)
import Capacitor
#endif

@objc(KxedRpcPlugin)
public final class KxedRpcPlugin: CAPPlugin, CAPBridgedPlugin, URLSessionDataDelegate {
    public let identifier = "KxedRpcPlugin"
    public let jsName = "KxedRpc"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "configure", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "call", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "startStream", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "cancelStream", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "ackStream", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "getStatus", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "clearCredentials", returnType: CAPPluginReturnPromise),
    ]

    private let stateQueue = DispatchQueue(label: "dev.kxed.capacitor.rpc.state")
    private let monitor = NWPathMonitor()
    private var isOnline = true
    private var baseUrl: URL?
    private var wsUrl: URL?
    private var defaultApiVersion: Int?
    private var loginContracts: Set<String> = ["auth.login", "login"]
    private var logoutContracts: Set<String> = ["auth.logout", "logout"]
    private var keychain = KxedKeychainStore()

    private lazy var urlSession: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.urlCache = nil
        return URLSession(configuration: config, delegate: self, delegateQueue: nil)
    }()

    private var activeCalls: [String: URLSessionTask] = [:]
    private var activeStreams: [String: KxedActiveRpcStream] = [:]
    private var taskToCallId: [Int: String] = [:]

    override public func load() {
        super.load()
        monitor.pathUpdateHandler = { [weak self] path in
            self?.stateQueue.async { self?.isOnline = (path.status == .satisfied) }
        }
        monitor.start(queue: DispatchQueue(label: "dev.kxed.capacitor.rpc.network"))
    }

    deinit {
        monitor.cancel()
        urlSession.invalidateAndCancel()
    }

    @objc public func configure(_ call: CAPPluginCall) {
        guard let rawBase = call.getString("baseUrl"), let url = URL(string: rawBase) else {
            kxedRejectError(call, status: 400, code: "invalid_config", message: "KxedRpc.configure requires a valid baseUrl")
            return
        }
        let rawWs = call.getString("wsUrl").flatMap { URL(string: $0) }
        let apiVer = call.getInt("apiVersion")
        let loginList = call.getArray("loginContracts", String.self)
        let logoutList = call.getArray("logoutContracts", String.self)
        let service = call.getString("keychainService")
        stateQueue.sync {
            self.baseUrl = url
            self.wsUrl = rawWs
            self.defaultApiVersion = apiVer
            if let loginList { self.loginContracts = Set(loginList) }
            if let logoutList { self.logoutContracts = Set(logoutList) }
            if let service, !service.isEmpty { self.keychain = KxedKeychainStore(service: service) }
        }
        call.resolve()
    }

    @objc public func getStatus(_ call: CAPPluginCall) {
        let (online, kc) = stateQueue.sync { (self.isOnline, self.keychain) }
        call.resolve([
            "online": online,
            "hasToken": (try? kc.loadToken()) != nil,
            "keychainAvailable": kc.isAvailable(),
        ])
    }

    @objc public func clearCredentials(_ call: CAPPluginCall) {
        let kc = stateQueue.sync { self.keychain }
        do {
            try kc.clearToken()
            call.resolve()
        } catch {
            kxedRejectError(call, status: 500, code: "keychain_unavailable", message: error.localizedDescription)
        }
    }

    @objc public func call(_ call: CAPPluginCall) {
        guard let name = call.getString("name"), !name.isEmpty,
              let callId = call.getString("callId"), !callId.isEmpty
        else {
            kxedRejectError(call, status: 400, code: "invalid_request", message: "Missing RPC name or callId")
            return
        }
        let (online, resolvedBase, defaultApi, kc) = stateQueue.sync {
            (self.isOnline, self.baseUrl, self.defaultApiVersion, self.keychain)
        }
        guard online else {
            kxedRejectError(call, status: 503, code: "unavailable", message: "network is offline", details: ["reason": "offline"])
            return
        }
        guard let request = KxedRpcHelpers.buildHttpRequest(name: name, call: call, baseUrl: resolvedBase, defaultApiVersion: defaultApi, keychain: kc) else {
            kxedRejectError(call, status: 500, code: "rpc_unconfigured", message: "KxedRpc baseUrl is not configured")
            return
        }

        let task = urlSession.dataTask(with: request) { [weak self] data, response, error in
            guard let self else { return }
            self.stateQueue.sync { _ = self.activeCalls.removeValue(forKey: callId) }
            if let nsErr = error as NSError? {
                if nsErr.domain == NSURLErrorDomain && nsErr.code == NSURLErrorCancelled {
                    kxedRejectError(call, status: 499, code: "rpc_cancelled", message: "rpc call cancelled")
                } else if nsErr.domain == NSURLErrorDomain && nsErr.code == NSURLErrorNotConnectedToInternet {
                    kxedRejectError(call, status: 503, code: "unavailable", message: "network is offline", details: ["reason": "offline"])
                } else {
                    kxedRejectError(call, status: 0, code: "rpc_disconnected", message: nsErr.localizedDescription)
                }
                return
            }
            guard let http = response as? HTTPURLResponse else {
                kxedRejectError(call, status: 0, code: "rpc_disconnected", message: "Invalid HTTP response")
                return
            }
            let rawData = data ?? Data()
            if http.statusCode == 401 { try? self.stateQueue.sync { self.keychain }.clearToken() }
            guard (200..<300).contains(http.statusCode) else {
                KxedRpcHelpers.rejectFromHttpError(call: call, statusCode: http.statusCode, data: rawData)
                return
            }
            let parsed: Any
            if rawData.isEmpty {
                parsed = NSNull()
            } else if let obj = try? JSONSerialization.jsonObject(with: rawData, options: [.fragmentsAllowed]) {
                parsed = obj
            } else {
                kxedRejectError(call, status: 502, code: "invalid_json", message: "Malformed JSON response from RPC endpoint")
                return
            }
            do {
                let sanitized = try self.handleCredentialLifecycle(procedureName: name, payload: parsed)
                call.resolve(["result": sanitized, "status": http.statusCode])
            } catch {
                kxedRejectError(call, status: 500, code: "keychain_unavailable", message: error.localizedDescription)
            }
        }
        stateQueue.sync { self.activeCalls[callId] = task }
        task.resume()
    }

    @objc public func startStream(_ call: CAPPluginCall) {
        guard let name = call.getString("name"), !name.isEmpty,
              let callId = call.getString("callId"), !callId.isEmpty
        else {
            kxedRejectError(call, status: 400, code: "invalid_request", message: "Missing stream name or callId")
            return
        }
        let (online, resolvedBase, resolvedWs, defaultApi, kc) = stateQueue.sync {
            (self.isOnline, self.baseUrl, self.wsUrl, self.defaultApiVersion, self.keychain)
        }
        guard online else {
            kxedRejectError(call, status: 503, code: "unavailable", message: "network is offline", details: ["reason": "offline"])
            return
        }
        if (call.getString("transportMode") ?? "auto") == "ws", let resolvedWs {
            startWebSocketStream(name: name, callId: callId, wsUrl: resolvedWs, call: call)
            return
        }
        guard let request = KxedRpcHelpers.buildHttpRequest(name: name, call: call, baseUrl: resolvedBase, defaultApiVersion: defaultApi, keychain: kc) else {
            kxedRejectError(call, status: 500, code: "rpc_unconfigured", message: "KxedRpc baseUrl is not configured")
            return
        }
        let stream = KxedActiveRpcStream(callId: callId, procedureName: name)
        stream.startCall = call
        let task = urlSession.dataTask(with: request)
        stream.dataTask = task
        stateQueue.sync {
            self.activeStreams[callId] = stream
            self.taskToCallId[task.taskIdentifier] = callId
        }
        task.resume()
    }

    @objc public func cancelStream(_ call: CAPPluginCall) {
        guard let callId = call.getString("callId"), !callId.isEmpty else {
            call.resolve()
            return
        }
        var callTask: URLSessionTask?
        var streamObj: KxedActiveRpcStream?
        stateQueue.sync {
            callTask = self.activeCalls.removeValue(forKey: callId)
            streamObj = self.activeStreams.removeValue(forKey: callId)
            if let tid = streamObj?.dataTask?.taskIdentifier { _ = self.taskToCallId.removeValue(forKey: tid) }
        }
        callTask?.cancel()
        if let streamObj {
            streamObj.cancelled = true
            streamObj.dataTask?.cancel()
            if let wsTask = streamObj.wsTask {
                wsTask.send(.string(#"{"corr":1,"kind":"cancel"}"#)) { _ in wsTask.cancel(with: .normalClosure, reason: nil) }
            }
            emitStreamFrame(callId: callId, frame: [
                "kind": "error",
                "payload": ["status": 499, "error": "rpc_cancelled", "code": "rpc_cancelled", "message": "rpc stream cancelled"],
            ])
        }
        call.resolve()
    }

    @objc public func ackStream(_ call: CAPPluginCall) {
        guard let callId = call.getString("callId"), !callId.isEmpty else {
            call.resolve()
            return
        }
        let n = max(1, call.getInt("n") ?? 32)
        var taskToResume: URLSessionDataTask?
        var wsToResume: URLSessionWebSocketTask?
        var streamRef: KxedActiveRpcStream?
        stateQueue.sync {
            guard let stream = self.activeStreams[callId] else { return }
            stream.unackedCount = max(0, stream.unackedCount - n)
            if stream.pausedForBackpressure && stream.unackedCount < 256 {
                stream.pausedForBackpressure = false
                taskToResume = stream.dataTask
                wsToResume = stream.wsTask
                streamRef = stream
            }
        }
        taskToResume?.resume()
        if let wsToResume, let streamRef {
            KxedRpcHelpers.receiveNextWsFrame(
                stream: streamRef, wsTask: wsToResume, stateQueue: stateQueue,
                removeStream: { [weak self] id in self?.stateQueue.sync { self?.activeStreams.removeValue(forKey: id) } },
                emitFrame: { [weak self] id, frame in self?.emitStreamFrame(callId: id, frame: frame) }
            )
        }
        call.resolve()
    }

    public func handleCredentialLifecycle(procedureName: String, payload: Any) throws -> Any {
        let (logins, logouts, kc) = stateQueue.sync { (self.loginContracts, self.logoutContracts, self.keychain) }
        return try KxedRpcHelpers.handleCredentialLifecycle(
            procedureName: procedureName, payload: payload,
            loginContracts: logins, logoutContracts: logouts, keychain: kc
        )
    }

    public func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse, completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        let stream: KxedActiveRpcStream? = stateQueue.sync {
            self.taskToCallId[dataTask.taskIdentifier].flatMap { self.activeStreams[$0] }
        }
        guard let stream, let http = response as? HTTPURLResponse else {
            completionHandler(stream == nil ? .allow : .cancel)
            return
        }
        if http.statusCode == 401 { try? stateQueue.sync { self.keychain }.clearToken() }
        stream.expectedKind = http.value(forHTTPHeaderField: "X-Kxed-Kind")
        let contentType = http.value(forHTTPHeaderField: "Content-Type") ?? ""
        if (200..<300).contains(http.statusCode) && contentType.hasPrefix("text/event-stream") && !stream.startResolved, let startCall = stream.startCall {
            stream.startResolved = true
            var payload: [String: Any] = ["callId": stream.callId]
            if let kind = stream.expectedKind { payload["kind"] = kind }
            startCall.resolve(payload)
        }
        completionHandler(.allow)
    }

    public func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        let stream: KxedActiveRpcStream? = stateQueue.sync {
            self.taskToCallId[dataTask.taskIdentifier].flatMap { self.activeStreams[$0] }
        }
        guard let stream else { return }
        stream.buffer.append(data)
        if stream.startResolved {
            KxedRpcHelpers.drainSseBuffer(stream: stream, dataTask: dataTask, stateQueue: stateQueue) { id, frame in
                self.emitStreamFrame(callId: id, frame: frame)
            }
        }
    }

    public func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let stream: KxedActiveRpcStream? = stateQueue.sync {
            self.taskToCallId.removeValue(forKey: task.taskIdentifier).flatMap { self.activeStreams.removeValue(forKey: $0) }
        }
        guard let stream else { return }
        if let nsErr = error as NSError? {
            if stream.cancelled || (nsErr.domain == NSURLErrorDomain && nsErr.code == NSURLErrorCancelled) { return }
            if !stream.startResolved, let startCall = stream.startCall {
                stream.startResolved = true
                kxedRejectError(startCall, status: 0, code: "rpc_disconnected", message: nsErr.localizedDescription)
            } else {
                emitStreamFrame(callId: stream.callId, frame: ["kind": "error", "payload": ["status": 0, "error": "rpc_disconnected", "message": nsErr.localizedDescription]])
            }
            return
        }
        if let http = task.response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            if !stream.startResolved, let startCall = stream.startCall {
                stream.startResolved = true
                KxedRpcHelpers.rejectFromHttpError(call: startCall, statusCode: http.statusCode, data: stream.buffer)
            } else {
                emitStreamFrame(callId: stream.callId, frame: ["kind": "error", "payload": KxedRpcHelpers.parseHttpErrorPayload(statusCode: http.statusCode, data: stream.buffer)])
            }
            return
        }
        if !stream.startResolved, let startCall = stream.startCall {
            stream.startResolved = true
            let obj = stream.buffer.isEmpty ? NSNull() : ((try? JSONSerialization.jsonObject(with: stream.buffer, options: [.fragmentsAllowed])) ?? NSNull())
            let singleVal = (try? handleCredentialLifecycle(procedureName: stream.procedureName, payload: obj)) ?? obj
            var res: [String: Any] = ["callId": stream.callId, "single": ["value": singleVal]]
            if let kind = stream.expectedKind { res["kind"] = kind }
            startCall.resolve(res)
            return
        }
        emitStreamFrame(callId: stream.callId, frame: ["kind": "done"])
    }

    private func startWebSocketStream(name: String, callId: String, wsUrl: URL, call: CAPPluginCall) {
        let (kc, apiVer) = stateQueue.sync { (self.keychain, self.defaultApiVersion) }
        KxedRpcHelpers.startWebSocketStream(
            name: name, callId: callId, wsUrl: wsUrl, call: call,
            urlSession: urlSession, keychain: kc, defaultApiVersion: apiVer, stateQueue: stateQueue,
            registerStream: { [weak self] s in self?.stateQueue.sync { self?.activeStreams[callId] = s } },
            removeStream: { [weak self] id in self?.stateQueue.sync { self?.activeStreams.removeValue(forKey: id) } },
            emitFrame: { [weak self] id, frame in self?.emitStreamFrame(callId: id, frame: frame) }
        )
    }

    private func emitStreamFrame(callId: String, frame: [String: Any]) {
        notifyListeners("kxedRpcFrame", data: ["callId": callId, "frame": frame])
    }
}

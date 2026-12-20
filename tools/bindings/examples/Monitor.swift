import Foundation

// Compile the Swift adapters in the host target. Do not block the main actor.
func inspect(_ endpoint:String)throws->MonitorSnapshot {
    try ServerApi.inspect(endpoint,id:UUID().uuidString.replacingOccurrences(of:"-",with:""),updates:false)
}
func diagnostics()throws->CoreDiagnostics {try ServerApi.diagnostics()}

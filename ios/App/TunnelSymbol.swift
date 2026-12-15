import SwiftUI

/// The warm exit reflects SSH state; it says nothing about packet interception.
struct TunnelSymbol: View {
    let connected: Bool
    let connecting: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @State private var bright = false

    var body: some View {
        ZStack {
            Canvas { context, size in
                context.scaleBy(x: size.width / 512, y: size.height / 512)
                context.fill(Path(roundedRect: CGRect(x:0,y:0,width:512,height:512), cornerRadius:112), with:.color(Color(red:0.11,green:0.16,blue:0.23)))
                for (left,spring,width,color) in [(104.0,254.0,30.0,Color(red:0.62,green:0.71,blue:0.80)),(164.0,278.0,24.0,Color(red:0.44,green:0.54,blue:0.64)),(211.0,304.0,18.0,Color(red:0.32,green:0.39,blue:0.48))] {
                    var arch=Path();arch.move(to:CGPoint(x:left,y:412));arch.addLine(to:CGPoint(x:left,y:spring))
                    arch.addArc(center:CGPoint(x:256,y:spring),radius:256-left,startAngle:.degrees(180),endAngle:.degrees(0),clockwise:false)
                    arch.addLine(to:CGPoint(x:512-left,y:412))
                    context.stroke(arch,with:.color(color),lineWidth:width)
                }
            }
            Canvas { context,size in
                context.scaleBy(x:size.width/512,y:size.height/512)
                let warm=Color(red:1,green:0.89,blue:0.68)
                if connected || connecting {
                    context.fill(Path(ellipseIn:CGRect(x:196,y:272,width:120,height:120)),with:.radialGradient(Gradient(colors:[warm.opacity(0.35),warm.opacity(0)]),center:CGPoint(x:256,y:332),startRadius:0,endRadius:60))
                }
                var door=Path();door.move(to:CGPoint(x:240,y:344));door.addLine(to:CGPoint(x:240,y:322))
                door.addArc(center:CGPoint(x:256,y:322),radius:16,startAngle:.degrees(180),endAngle:.degrees(0),clockwise:false)
                door.addLine(to:CGPoint(x:272,y:344));door.closeSubpath()
                context.fill(door,with:.color(connected || connecting ? warm : .gray))
            }
            .opacity(connected ? 1 : connecting ? reduceMotion ? 0.7 : bright ? 1 : 0.3 : 0.6)
            .animation(connecting && !reduceMotion && scenePhase == .active ? .easeInOut(duration:0.8).repeatForever(autoreverses:true) : nil, value:bright)
        }
        .onAppear { bright=connecting }
        .onChange(of:connecting) { bright=$0 }
        .onChange(of:scenePhase) { bright=$0 == .active && connecting }
        .accessibilityHidden(true)
    }
}

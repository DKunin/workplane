import SceneKit
import SwiftUI

struct Viewport: UIViewRepresentable {
    let meshes: [Int: WorkshopMesh]
    let selected: Int?
    let outline: [[Float]]?
    let fitRequest: Int
    let pick: (Int, [Double]) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(pick: pick) }

    func makeUIView(context: Context) -> SCNView {
        let view = SCNView()
        let scene = SCNScene()
        view.scene = scene
        view.isAccessibilityElement = true
        view.accessibilityLabel = "3D workplane"
        view.accessibilityHint = "Drag to orbit, pinch to zoom, and tap a face to edit it."
        view.backgroundColor = UIColor(red: 0.06, green: 0.10, blue: 0.14, alpha: 1)
        view.antialiasingMode = .multisampling4X
        view.allowsCameraControl = true

        let camera = SCNNode()
        camera.camera = SCNCamera()
        camera.camera?.zFar = 10_000
        camera.camera?.fieldOfView = 42
        camera.position = SCNVector3(45, 37, 65)
        camera.look(at: SCNVector3(0, 7, 0))
        scene.rootNode.addChildNode(camera)
        view.pointOfView = camera

        let ambient = SCNNode()
        ambient.light = SCNLight()
        ambient.light?.type = .ambient
        ambient.light?.intensity = 440
        scene.rootNode.addChildNode(ambient)
        let key = SCNNode()
        key.light = SCNLight()
        key.light?.type = .directional
        key.light?.intensity = 950
        key.eulerAngles = SCNVector3(-0.65, -0.5, 0)
        scene.rootNode.addChildNode(key)

        scene.rootNode.addChildNode(Self.grid())
        scene.rootNode.addChildNode(context.coordinator.objects)
        scene.rootNode.addChildNode(context.coordinator.highlight)
        let tap = UITapGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.tapped(_:)))
        view.addGestureRecognizer(tap)
        return view
    }

    func updateUIView(_ view: SCNView, context: Context) {
        let coordinator = context.coordinator
        coordinator.pick = pick
        coordinator.update(meshes, selected: selected)
        coordinator.updateOutline(outline)
        if coordinator.lastFit != fitRequest {
            coordinator.lastFit = fitRequest
            if !meshes.isEmpty { coordinator.fit(view) }
        }
    }

    private static func grid() -> SCNNode {
        let spacing: Float = 5
        let range = -50...50
        var points = [SCNVector3]()
        for step in range {
            let line = Float(step) * spacing
            points += [SCNVector3(line, -0.04, -250), SCNVector3(line, -0.04, 250),
                       SCNVector3(-250, -0.04, line), SCNVector3(250, -0.04, line)]
        }
        let source = SCNGeometrySource(vertices: points)
        let element = SCNGeometryElement(indices: points.indices.map(UInt32.init), primitiveType: .line)
        let geometry = SCNGeometry(sources: [source], elements: [element])
        geometry.firstMaterial?.lightingModel = .constant
        geometry.firstMaterial?.diffuse.contents = UIColor(red: 0.17, green: 0.29, blue: 0.36, alpha: 1)
        let node = SCNNode(geometry: geometry)
        node.categoryBitMask = 2
        return node
    }

    final class Coordinator: NSObject {
        let objects = SCNNode()
        let highlight = SCNNode()
        private var lastOutline: [[Float]]?
        var lastFit = -1
        private var installed: [Int: WorkshopMesh] = [:]
        private var nodes: [Int: SCNNode] = [:]
        var pick: (Int, [Double]) -> Void

        init(pick: @escaping (Int, [Double]) -> Void) { self.pick = pick }

        func update(_ meshes: [Int: WorkshopMesh], selected: Int?) {
            for index in Array(nodes.keys) where meshes[index] == nil {
                nodes.removeValue(forKey: index)?.removeFromParentNode()
                installed.removeValue(forKey: index)
            }
            for (index, mesh) in meshes {
                if installed[index] != mesh {
                    nodes[index]?.removeFromParentNode()
                    let node = Self.makeObject(mesh)
                    nodes[index] = node
                    installed[index] = mesh
                    objects.addChildNode(node)
                }
                nodes[index]?.geometry?.firstMaterial?.diffuse.contents = index == selected
                    ? UIColor(red: 0.34, green: 0.87, blue: 0.72, alpha: 1)
                    : UIColor(red: 0.25, green: 0.63, blue: 0.57, alpha: 1)
            }
        }

        func updateOutline(_ outline: [[Float]]?) {
            guard lastOutline != outline else { return }
            lastOutline = outline
            highlight.childNodes.forEach { $0.removeFromParentNode() }
            guard let outline, outline.count > 2 else { return }
            let points = outline.map { SIMD3<Float>($0[0], $0[2], -$0[1]) }
            let material = SCNMaterial()
            material.lightingModel = .constant
            material.diffuse.contents = UIColor(red: 1, green: 0.68, blue: 0.22, alpha: 1)
            for i in points.indices {
                let a = points[i]
                let b = points[(i + 1) % points.count]
                let mesh = SCNCylinder(radius: 0.055, height: CGFloat(simd_distance(a, b)))
                mesh.radialSegmentCount = 8
                mesh.materials = [material]
                let edge = SCNNode(geometry: mesh)
                edge.categoryBitMask = 2
                edge.simdPosition = (a + b) / 2
                edge.simdOrientation = simd_quatf(from: SIMD3<Float>(0, 1, 0), to: simd_normalize(b - a))
                highlight.addChildNode(edge)
            }
        }

        private static func makeObject(_ mesh: WorkshopMesh) -> SCNNode {
            func point(_ vertex: UInt32) -> SIMD3<Float> {
                let index = Int(vertex) * 3
                return SIMD3(mesh.vertices[index], mesh.vertices[index + 2], -mesh.vertices[index + 1])
            }
            var vertices = [SCNVector3]()
            var normals = [SCNVector3]()
            for start in stride(from: 0, to: mesh.triangles.count, by: 3) {
                let a = point(mesh.triangles[start])
                let b = point(mesh.triangles[start + 1])
                let c = point(mesh.triangles[start + 2])
                let cross = simd_cross(b-a, c-a)
                let normal = simd_length_squared(cross) > 0 ? simd_normalize(cross) : SIMD3(0, 1, 0)
                vertices += [SCNVector3(a), SCNVector3(b), SCNVector3(c)]
                normals += Array(repeating: SCNVector3(normal), count: 3)
            }
            let index = SCNGeometryElement(indices: vertices.indices.map(UInt32.init), primitiveType: .triangles)
            let geometry = SCNGeometry(sources: [SCNGeometrySource(vertices: vertices),
                                                  SCNGeometrySource(normals: normals)], elements: [index])
            geometry.firstMaterial?.lightingModel = .lambert
            let node = SCNNode(geometry: geometry)
            node.name = String(mesh.index)
            return node
        }

        func fit(_ view: SCNView) {
            guard let camera = view.pointOfView else { return }
            let (min, max) = objects.boundingBox
            let center = SIMD3<Float>((min.x+max.x)/2, (min.y+max.y)/2, (min.z+max.z)/2)
            let span = Swift.max(max.x-min.x, max.y-min.y, max.z-min.z, 12)
            let direction = simd_normalize(SIMD3<Float>(0.62, 0.52, 1))
            camera.simdPosition = center + direction * span * 2.45
            camera.look(at: SCNVector3(center))
            view.defaultCameraController.target = SCNVector3(center)
        }

        @objc func tapped(_ gesture: UITapGestureRecognizer) {
            guard let view = gesture.view as? SCNView,
                  let hit = view.hitTest(gesture.location(in: view), options: [.categoryBitMask: 1]).first,
                  let index = hit.node.name.flatMap(Int.init) else { return }
            let point = hit.worldCoordinates
            pick(index, [Double(point.x), -Double(point.z), Double(point.y)])
        }
    }
}

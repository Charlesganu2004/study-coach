"""Build Study Coach's open-book illustration with Blender's bundled Python.

blender --background --factory-startup --python scripts/create-studio-scene.py
Optional arguments after --: --output FILE.glb, --preview FILE.png, --blend FILE.blend.
"""

import argparse
import math
import os
import sys
from pathlib import Path

import bpy
from mathutils import Vector


ROOT = Path(__file__).resolve().parents[1]
TAU = math.tau


def linear(channel):
    value = int(channel, 16) / 255
    return value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4


def material(name, hex_color, metallic=0, roughness=0.62):
    rgb = tuple(linear(hex_color[i:i + 2]) for i in (0, 2, 4))
    result = bpy.data.materials.new(name)
    result.diffuse_color = (*rgb, 1)
    result.use_nodes = True
    surface = result.node_tree.nodes.get("Principled BSDF")
    surface.inputs["Base Color"].default_value = (*rgb, 1)
    surface.inputs["Roughness"].default_value = roughness
    surface.inputs["Metallic"].default_value = metallic
    return result


class Mesh:
    """Batch compatible pieces into a node with a small set of material slots."""

    def __init__(self):
        self.vertices = []
        self.faces = []
        self.surfaces = []
        self.materials = []

    def add(self, vertices, faces, surface, smooth=False):
        first = len(self.vertices)
        self.vertices.extend(tuple(v) for v in vertices)
        if surface not in self.materials:
            self.materials.append(surface)
        slot = self.materials.index(surface)
        for face in faces:
            self.faces.append(tuple(first + i for i in face))
            self.surfaces.append((slot, smooth))

    def object(self, name):
        geometry = bpy.data.meshes.new(name)
        geometry.from_pydata(self.vertices, [], self.faces)
        for item in self.materials:
            geometry.materials.append(item)
        for polygon, (slot, smooth) in zip(geometry.polygons, self.surfaces):
            polygon.material_index = slot
            polygon.use_smooth = smooth
        geometry.update()
        obj = bpy.data.objects.new(name, geometry)
        bpy.context.collection.objects.link(obj)
        return obj


def rounded_box(mesh, center, width, height, depth, radius, surface, bevel=0.018):
    cx, cy, cz = center
    bevel = min(bevel, depth * 0.42, radius * 0.48)
    vertices, faces = [], []
    levels = [(-depth / 2, bevel), (-depth / 2 + bevel, 0),
              (depth / 2 - bevel, 0), (depth / 2, bevel)]
    for z, inset in levels:
        for sx, sy, start in [(1, 1, 0), (-1, 1, 90), (-1, -1, 180), (1, -1, 270)]:
            for index in range(6):
                angle = math.radians(start + index * 18)
                vertices.append((cx + sx * (width / 2 - radius) + (radius - inset) * math.cos(angle),
                                 cy + sy * (height / 2 - radius) + (radius - inset) * math.sin(angle),
                                 cz + z))
    count = 24
    for level in range(len(levels) - 1):
        for i in range(count):
            a = level * count + i
            b = level * count + (i + 1) % count
            faces.append((a, b, b + count, a + count))
    mesh.add(vertices, faces, surface, True)
    mesh.add(vertices[:count], [tuple(reversed(range(count)))], surface)
    mesh.add(vertices[-count:], [tuple(range(count))], surface)


def tube(mesh, coords, radius, surface, sides=8):
    points = [Vector(p) for p in coords]
    vertices, faces = [], []
    for index, point in enumerate(points):
        direction = (points[min(index + 1, len(points) - 1)] - points[max(index - 1, 0)]).normalized()
        reference = Vector((0, 0, 1)) if abs(direction.z) < 0.95 else Vector((0, 1, 0))
        u = direction.cross(reference).normalized()
        v = direction.cross(u).normalized()
        for i in range(sides):
            angle = TAU * i / sides
            vertices.append(point + radius * (u * math.cos(angle) + v * math.sin(angle)))
    for level in range(len(points) - 1):
        for i in range(sides):
            a = level * sides + i
            b = level * sides + (i + 1) % sides
            faces.append((a, b, b + sides, a + sides))
    faces.extend([tuple(reversed(range(sides))), tuple(range(len(vertices) - sides, len(vertices)))])
    mesh.add(vertices, faces, surface, True)


def orb(mesh, center, radii, surface):
    cx, cy, cz = center
    rx, ry, rz = radii
    vertices = [(cx, cy, cz - rz)]
    faces = []
    sides, bands = 16, 8
    for j in range(1, bands):
        latitude = math.pi * j / bands - math.pi / 2
        for i in range(sides):
            a = TAU * i / sides
            vertices.append((cx + rx * math.cos(latitude) * math.cos(a),
                             cy + ry * math.cos(latitude) * math.sin(a), cz + rz * math.sin(latitude)))
    top = len(vertices)
    vertices.append((cx, cy, cz + rz))
    for i in range(sides):
        j = (i + 1) % sides
        faces.append((0, 1 + j, 1 + i))
        for level in range(bands - 2):
            a, b = 1 + level * sides + i, 1 + level * sides + j
            faces.append((a, b, b + sides, a + sides))
        faces.append((top - sides + i, top - sides + j, top))
    mesh.add(vertices, faces, surface, True)


def paper_height(x, y):
    distance = abs(x)
    crown = 0.29 * (1 - math.exp(-distance * 5.5)) * math.exp(-distance * 0.83)
    return 0.33 + crown + 0.014 * math.cos(y * 1.7) + 0.018 * (distance / 2.15) ** 3 * y


def leaf(mesh, side, layer, surface):
    width = 2.12 + layer * 0.012
    half_depth = 1.22 + layer * 0.006
    nx, ny = 22, 8
    points, faces = [], []
    for j in range(ny + 1):
        y = (2 * j / ny - 1) * half_depth
        for i in range(nx + 1):
            u = i / nx
            x = side * (0.025 + width * u - 0.035 * u ** 5 * (abs(y) / half_depth) ** 8)
            points.append((x, y, paper_height(x, y) - (4 - layer) * 0.040))
    row = nx + 1
    for j in range(ny):
        for i in range(nx):
            a = j * row + i
            face = (a, a + 1, a + row + 1, a + row)
            faces.append(face if side > 0 else tuple(reversed(face)))
    mesh.add(points, faces, surface, True)
    boundary = list(range(row)) + [j * row + nx for j in range(1, ny + 1)]
    boundary += [ny * row + i for i in range(nx - 1, -1, -1)] + [j * row for j in range(ny - 1, 0, -1)]
    if side < 0:
        boundary.reverse()
    upper = [points[i] for i in boundary]
    lower = [(x, y, z - 0.036) for x, y, z in upper]
    n = len(upper)
    mesh.add(lower + upper, [(i, (i + 1) % n, n + (i + 1) % n, n + i) for i in range(n)], surface)


def page_line(mesh, coords, radius, surface):
    line = []
    for (ax, ay), (bx, by) in zip(coords, coords[1:]):
        pieces = max(1, math.ceil(math.hypot(bx - ax, by - ay) / 0.12))
        for n in range(pieces):
            x, y = ax + (bx - ax) * n / pieces, ay + (by - ay) * n / pieces
            line.append((x, y, paper_height(x, y) + 0.013))
    x, y = coords[-1]
    line.append((x, y, paper_height(x, y) + 0.013))
    tube(mesh, line, radius, surface)


def scene_objects():
    ivory = material("Vellum", "f3e4c5")
    cream = material("Warm page edges", "d7c8a5")
    sand = material("Bound signatures", "bcad90")
    jade = material("Forest linen", "245953", roughness=0.48)
    leather = material("Binding", "193f40")
    dark = material("Page ink", "345f5c")
    brass = material("Satin brass", "d8a756", 0.38, 0.37)
    rust = material("Woven bookmark", "d77951", roughness=0.75)
    mint = material("Mint enamel", "99dfc5", 0.12, 0.4)
    card = material("Recall card", "386f69", 0.08, 0.45)
    stone = material("Card ruling", "acd1b9")

    book = Mesh()
    for side in (-1, 1):
        rounded_box(book, (side * 1.13, 0, 0.04), 2.24, 2.66, 0.15, 0.13, jade, 0.035)
        rounded_box(book, (side * 1.13, 0, 0.115), 2.17, 2.59, 0.055, 0.10, leather)
        for layer, color in enumerate([sand, cream, sand, cream, ivory]):
            leaf(book, side, layer, color)
    tube(book, [(0, -1.32, .08), (0, 1.32, .08)], .105, leather, 16)
    for y in (-1.15, -1.04, 1.04, 1.15):
        tube(book, [(0, y - .013, .08), (0, y + .013, .08)], .109, brass, 16)
    page_line(book, [(-1.86, .83), (-1.09, .83)], .029, dark)
    page_line(book, [(-1.86, .60), (-1.41, .60)], .018, brass)
    for n, length in enumerate((1.28, 1.12, 1.34, .97, 1.23, .76)):
        y = .34 - n * .185
        page_line(book, [(-1.85, y), (-1.85 + length, y)], .014, dark)
    page_line(book, [(.47, .87), (1.19, .87)], .028, dark)
    page_line(book, [(.47, .65), (1.65, .65)], .014, brass)
    graph = [(1.12, .30), (.66, -.25), (1.64, -.22), (1.24, -.74)]
    for start, end in ((0,1),(0,2),(1,3),(2,3)):
        page_line(book, [graph[start], graph[end]], .022, dark)
    for n, (x, y) in enumerate(graph):
        orb(book, (x,y,paper_height(x,y)+.034), (.080,.080,.028), brass if n==0 else jade)
    ribbon = [(-.36, .34, paper_height(-.36,.34)+.035), (-.36,-.65,paper_height(-.36,-.65)+.035),
              (-.35,-1.20,paper_height(-.35,-1.20)+.035), (-.34,-1.31,.40),
              (-.325,-1.37,.28), (-.30,-1.46,.13)]
    ribbon_points = [(x + offset,y,z) for x,y,z in ribbon for offset in (-.095,.095)]
    ribbon_faces = [(2*i,2*i+2,2*i+3,2*i+1) for i in range(len(ribbon)-1)]
    ribbon_points.extend([(-.395,-1.59,.085),(-.297,-1.535,.105),(-.205,-1.59,.085)])
    a = 2*(len(ribbon)-1)
    ribbon_faces.extend([(a,a+2,a+3),(a,a+3,a+1),(a+1,a+3,a+4)])
    book.add(ribbon_points, ribbon_faces, rust, True)
    book_object = book.object("Open_Book")

    left = Mesh()
    rounded_box(left,(0,0,0),1.56,.96,.072,.09,card)
    rounded_box(left,(0,0,.041),1.43,.83,.026,.065,leather,.004)
    for y, end in ((.25,.02),(.075,.44),(-.08,.29),(-.23,-.08)):
        tube(left,[(-.49,y,.064),(end,y,.064)],.018,stone)
    orb(left,(.51,.24,.069),(.06,.06,.022),brass)
    left_obj=left.object("Recall_Left")
    left_obj.location=(-1.62,.94,1.48)
    left_obj.rotation_euler=tuple(math.radians(v) for v in (54,-5,-12))

    right=Mesh()
    rounded_box(right,(0,0,0),1.15,1.00,.102,.105,jade)
    rounded_box(right,(0,0,.057),1.02,.87,.024,.078,card,.004)
    # Raised seal with a three-dimensional check mark.
    angles=[TAU*i/32 for i in range(33)]
    tube(right,[(.207*math.cos(t),.06+.207*math.sin(t),.085) for t in angles],.018,brass)
    tube(right,[(-.105,.07,.095),(-.02,-.005,.095),(.123,.15,.095)],.028,mint)
    tube(right,[(-.31,-.27,.085),(.31,-.27,.085)],.016,stone)
    right_obj=right.object("Recall_Right")
    right_obj.location=(1.69,.98,1.68)
    right_obj.rotation_euler=tuple(math.radians(v) for v in (55,7,11))

    orbit=Mesh()
    def orbit_point(t):
        return (2.63*math.cos(t), .18+1.48*math.sin(t), .94+.70*math.sin(t)+.11*math.cos(t))
    for start,end in ((-.58,.90),(1.04,2.73),(2.90,3.48)):
        tube(orbit,[orbit_point(start+(end-start)*i/40) for i in range(41)],.012,brass)
    for t in (.99,2.82,3.53):
        orb(orbit,orbit_point(t),(.037,.037,.037),mint)
    orbit.object("Brass_Orbit")
    marker=Mesh()
    orb(marker,(0,0,0),(.087,.087,.087),brass)
    marker_obj=marker.object("Brass_Orbit_Marker")
    marker_obj.location=orbit_point(.32)
    scene = bpy.context.scene
    scene.frame_start, scene.frame_end = 1, 145
    scene.render.fps = 24
    left_origin, right_origin = left_obj.location.copy(), right_obj.location.copy()
    left_angles, right_angles = left_obj.rotation_euler.copy(), right_obj.rotation_euler.copy()
    # All actions share frame one and the same closing pose. Blender bakes
    # their transforms to glTF sampler channels; no skeleton is required.
    for frame in range(1, 146, 3):
        angle = TAU * (frame - 1) / 144
        left_obj.location = left_origin + Vector((.032 * math.sin(angle), 0, .092 * math.sin(angle)))
        left_obj.rotation_euler = (left_angles.x + .036 * math.sin(angle),
                                   left_angles.y + .042 * math.sin(angle), left_angles.z)
        right_obj.location = right_origin + Vector((-.038 * math.sin(angle), 0, .070 * (1 - math.cos(angle))))
        right_obj.rotation_euler = (right_angles.x, right_angles.y - .051 * math.sin(angle),
                                    right_angles.z + .026 * (1 - math.cos(angle)))
        for obj in (left_obj, right_obj):
            obj.keyframe_insert(data_path="location", frame=frame)
            obj.keyframe_insert(data_path="rotation_euler", frame=frame)
        book_object.rotation_euler.z = .014 * math.sin(angle)
        book_object.keyframe_insert(data_path="rotation_euler", frame=frame)
        marker_obj.location = orbit_point(.32 + .53 * math.sin(angle))
        marker_obj.keyframe_insert(data_path="location", frame=frame)
    scene.frame_set(1)


def preview_scene(scene):
    target = Vector((0,0,.78))
    camera = bpy.data.cameras.new("Studio lens")
    obj = bpy.data.objects.new("Studio camera", camera)
    scene.collection.objects.link(obj)
    obj.location = (4.95,-7.65,5.65)
    obj.rotation_euler = (target - obj.location).to_track_quat("-Z","Y").to_euler()
    camera.type = "ORTHO"
    camera.ortho_scale = 6.25
    scene.camera = obj
    for name,position,energy,size,color in [
        ("Window",(-3,-4,7),610,5,(1,.88,.71)),
        ("Fill",(4,-3,5),370,4,(.77,.92,1)),
        ("Rim",(-2,5,5),690,3,(.67,1,.88))]:
        light=bpy.data.lights.new(name,"AREA")
        light.energy,light.shape,light.size,light.color=energy,"DISK",size,color
        obj=bpy.data.objects.new(name,light)
        scene.collection.objects.link(obj)
        obj.location=position
        obj.rotation_euler=(target-obj.location).to_track_quat("-Z","Y").to_euler()
    scene.world.color=(.055,.055,.055)
    scene.render.engine="CYCLES"
    scene.cycles.samples=6
    scene.cycles.use_denoising=True
    scene.render.threads_mode="FIXED"
    scene.render.threads=max(1, min(8, os.cpu_count() or 1))
    scene.render.resolution_percentage=100
    scene.render.film_transparent=True


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--output",type=Path,default=ROOT/"web"/"studio.glb")
    parser.add_argument("--preview",type=Path)
    parser.add_argument("--preview-width",type=int,default=5120)
    parser.add_argument("--blend",type=Path)
    options=parser.parse_args(sys.argv[sys.argv.index("--")+1:] if "--" in sys.argv else [])
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.object.delete(use_global=False)
    scene_objects()
    options.output.parent.mkdir(parents=True,exist_ok=True)
    flags = dict(filepath=str(options.output.resolve()), export_format="GLB",
                 export_animations=True, export_cameras=False, export_lights=False,
                 export_texcoords=False, export_tangents=False, export_normals=True,
                 export_frame_range=True, export_force_sampling=True, export_frame_step=2)
    properties = bpy.ops.export_scene.gltf.get_rna_type().properties
    if "export_animation_mode" in properties and "SCENE" in {
            item.identifier for item in properties["export_animation_mode"].enum_items}:
        flags["export_animation_mode"] = "SCENE"
    if "export_anim_scene_split_object" in properties:
        flags["export_anim_scene_split_object"] = False
    bpy.ops.export_scene.gltf(**flags)
    size=options.output.stat().st_size
    if not 0 < size < 2*1024*1024:
        raise RuntimeError(f"Unexpected GLB size: {size} bytes")
    if options.blend or options.preview:
        scene=bpy.context.scene
        preview_scene(scene)
        scene.render.resolution_x=options.preview_width
        scene.render.resolution_y=round(options.preview_width*9/16)
        if options.blend:
            options.blend.parent.mkdir(parents=True,exist_ok=True)
            bpy.ops.wm.save_as_mainfile(filepath=str(options.blend.resolve()))
        if options.preview:
            options.preview.parent.mkdir(parents=True,exist_ok=True)
            settings = scene.render.image_settings
            settings.file_format = "WEBP" if options.preview.suffix.lower() == ".webp" else "PNG"
            settings.color_mode = "RGBA"
            settings.quality = 88
            scene.render.filepath=str(options.preview.resolve())
            bpy.ops.render.render(write_still=True)
    print(f"Exported {size:,} bytes to {options.output}")


if __name__=="__main__":
    main()

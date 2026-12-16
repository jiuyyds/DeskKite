#ifndef DESKKITE_MESH_H
#define DESKKITE_MESH_H

#include <stdint.h>

typedef struct DKMesh DKMesh;
typedef struct {
    uint16_t gateway;
    uint16_t stream;
} DKMeshPorts;

// The caller serializes operations on an instance and stops it once.
DKMesh *dk_mesh_start(const char *config_json);
void dk_mesh_stop(DKMesh *mesh);
void dk_mesh_close_forwards(DKMesh *mesh);
#if defined(__APPLE__)
#include <TargetConditionals.h>
#if TARGET_OS_OSX
int32_t dk_mesh_set_hosting(DKMesh *mesh, int32_t enabled, uint16_t gateway, uint16_t stream);
#endif
#endif

// 2 = direct, 1 = relayed, 0 = waiting for a route, -1 = invalid input or bind failure.
int32_t dk_mesh_forward(DKMesh *mesh, const char *ipv4, uint16_t stream_port, DKMeshPorts *ports);

#endif

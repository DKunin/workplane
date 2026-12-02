#ifndef WORKPLANE_BRIDGE_H
#define WORKPLANE_BRIDGE_H

typedef struct Workshop Workshop;
Workshop *workplane_create(void);
char *workplane_send(Workshop *workshop, const char *request);
void workplane_free_string(char *value);
void workplane_destroy(Workshop *workshop);

#endif

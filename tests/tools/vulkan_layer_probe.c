/* Real loader/driver smoke test. Run both ELF32 and ELF64 builds. */
#include <stdio.h>
#include <string.h>
#include <vulkan/vulkan.h>

int main(void) {
    unsigned bits = sizeof(void *) * 8;
    VkLayerProperties layers[128];
    uint32_t count = 128;
    VkResult result = vkEnumerateInstanceLayerProperties(&count, layers);
    if (result != VK_SUCCESS && result != VK_INCOMPLETE) return 1;
    const char *hud = bits == 32 ? "VK_LAYER_MANGOHUD_overlay_x86" : "VK_LAYER_MANGOHUD_overlay_x86_64";
    int found_hud = 0, found_basalt = 0;
    for (uint32_t i = 0; i < count && i < 128; i++) {
        if (!strcmp(layers[i].layerName, hud)) found_hud = 1;
        if (!strcmp(layers[i].layerName, "VK_LAYER_VKBASALT_post_processing")) found_basalt = 1;
    }
    printf("ELF%u: MangoHud manifest=%d, vkBasalt manifest=%d\n", bits, found_hud, found_basalt);
    if (!found_hud || !found_basalt) return 2;
    VkApplicationInfo app = { .sType = VK_STRUCTURE_TYPE_APPLICATION_INFO, .pApplicationName = "Adrenalina layer probe", .apiVersion = VK_API_VERSION_1_1 };
    VkInstanceCreateInfo create = { .sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &app };
    VkInstance instance = VK_NULL_HANDLE;
    result = vkCreateInstance(&create, NULL, &instance);
    printf("vkCreateInstance=%d\n", result);
    if (result != VK_SUCCESS) return 3;
    VkPhysicalDevice devices[32];
    count = 32;
    result = vkEnumeratePhysicalDevices(instance, &count, devices);
    for (uint32_t i = 0; i < count && i < 32; i++) {
        VkPhysicalDeviceProperties properties;
        vkGetPhysicalDeviceProperties(devices[i], &properties);
        printf("GPU: %s\n", properties.deviceName);
    }
    vkDestroyInstance(instance, NULL);
    return result == VK_SUCCESS && count ? 0 : 4;
}

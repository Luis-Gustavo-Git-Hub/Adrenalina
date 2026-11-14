// SPDX-License-Identifier: MIT
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>

static int supports_pci_bus_info(VkPhysicalDevice device) {
    uint32_t count = 0;
    if (vkEnumerateDeviceExtensionProperties(device, NULL, &count, NULL) != VK_SUCCESS || !count)
        return 0;
    VkExtensionProperties *extensions = calloc(count, sizeof(*extensions));
    if (!extensions)
        return 0;
    int supported = 0;
    if (vkEnumerateDeviceExtensionProperties(device, NULL, &count, extensions) == VK_SUCCESS) {
        for (uint32_t i = 0; i < count; ++i)
            if (strcmp(extensions[i].extensionName, VK_EXT_PCI_BUS_INFO_EXTENSION_NAME) == 0)
                supported = 1;
    }
    free(extensions);
    return supported;
}

int main(int argc, char **argv) {
    unsigned vendor, model, domain, bus, slot, function;
    int consumed = 0;
    if (argc != 2 || sscanf(argv[1], "%x:%x-%*x:%*x-%x:%x:%x.%x%n",
            &vendor, &model, &domain, &bus, &slot, &function, &consumed) != 6 ||
            argv[1][consumed] != '\0')
        return EXIT_FAILURE;

    const VkApplicationInfo application = {
        .sType = VK_STRUCTURE_TYPE_APPLICATION_INFO,
        .pApplicationName = "Adrenalina",
        .apiVersion = VK_API_VERSION_1_2,
    };
    const VkInstanceCreateInfo create = {
        .sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        .pApplicationInfo = &application,
    };
    VkInstance instance;
    if (vkCreateInstance(&create, NULL, &instance) != VK_SUCCESS)
        return EXIT_FAILURE;

    int status = EXIT_FAILURE;
    uint32_t count = 0;
    VkPhysicalDevice *devices = NULL;
    if (vkEnumeratePhysicalDevices(instance, &count, NULL) != VK_SUCCESS || !count)
        goto done;
    devices = calloc(count, sizeof(*devices));
    if (!devices || vkEnumeratePhysicalDevices(instance, &count, devices) != VK_SUCCESS)
        goto done;

    VkPhysicalDevice selected = VK_NULL_HANDLE;
    VkPhysicalDevice without_slot = VK_NULL_HANDLE;
    uint32_t matches = 0;
    for (uint32_t i = 0; i < count; ++i) {
        VkPhysicalDeviceProperties properties;
        vkGetPhysicalDeviceProperties(devices[i], &properties);
        if (properties.vendorID != vendor || properties.deviceID != model)
            continue;
        ++matches;
        if (!supports_pci_bus_info(devices[i])) {
            without_slot = devices[i];
            continue;
        }
        VkPhysicalDevicePCIBusInfoPropertiesEXT pci = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PCI_BUS_INFO_PROPERTIES_EXT,
        };
        VkPhysicalDeviceProperties2 query = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &pci,
        };
        vkGetPhysicalDeviceProperties2(devices[i], &query);
        if (pci.pciDomain == domain && pci.pciBus == bus &&
                pci.pciDevice == slot && pci.pciFunction == function) {
            selected = devices[i];
            break;
        }
    }
    if (selected == VK_NULL_HANDLE && matches == 1)
        selected = without_slot;
    if (selected != VK_NULL_HANDLE) {
        VkPhysicalDeviceProperties properties;
        vkGetPhysicalDeviceProperties(selected, &properties);
        VkPhysicalDeviceDriverProperties driver = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DRIVER_PROPERTIES,
        };
        if (properties.apiVersion >= VK_API_VERSION_1_2) {
            VkPhysicalDeviceProperties2 query = {
                .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &driver,
            };
            vkGetPhysicalDeviceProperties2(selected, &query);
        }
        printf("%s\n%u.%u.%u\n%s\n%s\n", properties.deviceName,
            VK_API_VERSION_MAJOR(properties.apiVersion), VK_API_VERSION_MINOR(properties.apiVersion),
            VK_API_VERSION_PATCH(properties.apiVersion), driver.driverName, driver.driverInfo);
        status = EXIT_SUCCESS;
    }

done:
    free(devices);
    vkDestroyInstance(instance, NULL);
    return status;
}

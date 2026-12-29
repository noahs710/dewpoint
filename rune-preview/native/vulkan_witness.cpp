// Optional GPU runtime helper. Build against Vulkan SDK; the normal Rune app
// dynamically loads the separately pinned DLL and has no SDK dependency.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <dxgi1_4.h>
#include <vulkan/vulkan.h>
#include <algorithm>
#include <cstdio>
#include <cstring>
#include <cstdint>
#include <string>
#include <vector>
extern "C" __declspec(dllexport) int dewpoint_vk_witness(const char* description,char* key,size_t cap,uint64_t* budget,uint64_t* usage,uint64_t* dedicated){
 if(!description||!key||cap<128||!budget||!usage||!dedicated)return -1;*budget=*usage=*dedicated=0;key[0]=0;
 VkApplicationInfo app{VK_STRUCTURE_TYPE_APPLICATION_INFO};app.apiVersion=VK_API_VERSION_1_1;VkInstanceCreateInfo ci{VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};ci.pApplicationInfo=&app;VkInstance vk{};if(vkCreateInstance(&ci,nullptr,&vk)!=VK_SUCCESS)return -1;
 uint32_t count=0;if(vkEnumeratePhysicalDevices(vk,&count,nullptr)!=VK_SUCCESS||count==0||count>16){vkDestroyInstance(vk,nullptr);return -1;}
 std::vector<VkPhysicalDevice> devices(count);if(vkEnumeratePhysicalDevices(vk,&count,devices.data())!=VK_SUCCESS){vkDestroyInstance(vk,nullptr);return -1;}
 LUID luid{};uint32_t vendor=0, device=0, driver=0;uint8_t dev_uuid[VK_UUID_SIZE]{},driver_uuid[VK_UUID_SIZE]{};int matches=0;
 for(auto d:devices){VkPhysicalDeviceIDProperties id{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES};VkPhysicalDeviceProperties2 p{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2};p.pNext=&id;vkGetPhysicalDeviceProperties2(d,&p);
  if(std::strcmp(p.properties.deviceName,description)==0){matches++;if(p.properties.deviceType!=VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU||!id.deviceLUIDValid)continue;static_assert(sizeof(luid)==VK_LUID_SIZE);std::memcpy(&luid,id.deviceLUID,sizeof(luid));vendor=p.properties.vendorID;device=p.properties.deviceID;driver=p.properties.driverVersion;std::memcpy(dev_uuid,id.deviceUUID,sizeof(dev_uuid));std::memcpy(driver_uuid,id.driverUUID,sizeof(driver_uuid));}}
 vkDestroyInstance(vk,nullptr);if(matches!=1||vendor==0||device==0||!std::any_of(dev_uuid,dev_uuid+VK_UUID_SIZE,[](uint8_t x){return x!=0;})||!std::any_of(driver_uuid,driver_uuid+VK_UUID_SIZE,[](uint8_t x){return x!=0;}))return -1;
 IDXGIFactory4* factory=nullptr;if(FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory))))return -1;IDXGIAdapter3* adapter=nullptr;auto hr=factory->EnumAdapterByLuid(luid,IID_PPV_ARGS(&adapter));factory->Release();if(FAILED(hr)||!adapter)return -1;
 DXGI_ADAPTER_DESC desc{};DXGI_QUERY_VIDEO_MEMORY_INFO mem{};hr=adapter->GetDesc(&desc);auto memhr=adapter->QueryVideoMemoryInfo(0,DXGI_MEMORY_SEGMENT_GROUP_LOCAL,&mem);adapter->Release();if(FAILED(hr)||FAILED(memhr)||desc.VendorId!=vendor||desc.DeviceId!=device||desc.DedicatedVideoMemory==0||mem.Budget==0||mem.CurrentUsage>mem.Budget)return -1;
 char a[33]{},b[33]{};for(size_t i=0;i<VK_UUID_SIZE;i++){std::snprintf(a+2*i,3,"%02x",dev_uuid[i]);std::snprintf(b+2*i,3,"%02x",driver_uuid[i]);}
 const int n=std::snprintf(key,cap,"%08x-%08x-%08x-%s-%s",vendor,device,driver,a,b);if(n<0||static_cast<size_t>(n)>=cap)return -1;
 *budget=mem.Budget;*usage=mem.CurrentUsage;*dedicated=desc.DedicatedVideoMemory;return 0;
}

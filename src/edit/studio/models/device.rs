//! Match the DXGI index shown by the performance inspector. This function
//! is called only on an initialized WinRT worker for explicit GPU selection.
use windows::{
    AI::MachineLearning::LearningModelDevice,
    Graphics::DirectX::Direct3D11::IDirect3DDevice,
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice},
            Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIFactory1},
        },
        System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice,
    },
    core::{Error, Interface, Result},
};

pub(crate) fn selected(index: u32) -> Result<LearningModelDevice> {
    // SAFETY: all native interfaces are scoped to this worker. The API
    // writes to one initialized Option owned here. COM references keep the
    // selected device alive after the temporary factory is dropped.
    let device = unsafe {
        let factory = CreateDXGIFactory1::<IDXGIFactory1>()?;
        let adapter = factory.EnumAdapters1(index)?.cast::<IDXGIAdapter>()?;
        let mut d3d = None;
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut d3d),
            None,
            None,
        )?;
        let dxgi = d3d.ok_or_else(Error::from_win32)?.cast::<IDXGIDevice>()?;
        CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast::<IDirect3DDevice>()?
    };
    LearningModelDevice::CreateFromDirect3D11Device(&device)
}
